#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::probes"))]
use super::*;

const BODY_START: usize = 1;

fn resolve_end(body: &str, changed_line: usize) -> BindingPredicateResolution {
    resolve_changed_binding_uses(
        "end",
        "input.rfind(delim).map_or(0, |idx| idx)",
        body,
        BODY_START,
        changed_line,
    )
}

fn blocked_scope(resolution: &BindingPredicateResolution) -> Result<BindingUseScope, String> {
    match resolution {
        BindingPredicateResolution::NoDirectUse { scope } => Ok(scope.clone()),
        BindingPredicateResolution::DirectUses(uses) => {
            Err(format!("expected no direct use, got {uses:?}"))
        }
    }
}

fn direct_uses(
    resolution: &BindingPredicateResolution,
) -> Result<&[ChangedBindingPredicateUse], String> {
    match resolution {
        BindingPredicateResolution::DirectUses(uses) => Ok(uses),
        BindingPredicateResolution::NoDirectUse { scope } => {
            Err(format!("expected direct uses, blocked by {scope:?}"))
        }
    }
}

#[test]
fn resolves_changed_binding_to_equality_predicate() -> Result<(), String> {
    let body = "pub fn split(input: &str, delim: char) -> &str {\n    let end = input.rfind(delim).map_or(0, |idx| idx);\n    let start = delim.chars().next().map_or(0, |c| c.len_utf8());\n    if end == start {\n        &input[..end]\n    } else {\n        input\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].predicate_line, 4);
    assert_eq!(uses[0].predicate_expression, "if end == start {");
    assert_eq!(uses[0].operand_side, PredicateOperandSide::Left);
    assert_eq!(
        uses[0].value_resolution,
        BindingValueResolution::Unresolved {
            earliest_operation: ".rfind(".to_string()
        }
    );
    Ok(())
}

#[test]
fn literal_initializer_resolves_to_text() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let limit = 10;\n    limit > 2\n}\n";
    let resolution = resolve_changed_binding_uses("limit", "10", body, BODY_START, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(
        uses[0].value_resolution,
        BindingValueResolution::ResolvedToText("10".to_string())
    );
    Ok(())
}

#[test]
fn earliest_operation_is_leftmost_not_first_listed() {
    // `.rfind(` is listed before `+`, but `+` is the leftmost
    // operation in the initializer, so it is the named edge.
    let resolution = value_resolution("a + b.rfind(c)");
    assert_eq!(
        resolution,
        BindingValueResolution::Unresolved {
            earliest_operation: "+".to_string()
        }
    );
}

#[test]
fn unsupported_calls_and_arithmetic_stay_unresolved() {
    let cases = [
        ("input.len()", "input.len("),
        ("compute(x)", "compute("),
        ("x - 1", "-"),
        ("a * b", "*"),
    ];
    for (initializer, operation) in cases {
        assert_eq!(
            value_resolution(initializer),
            BindingValueResolution::Unresolved {
                earliest_operation: operation.to_string()
            },
            "initializer `{initializer}` must stay unresolved"
        );
    }
}

#[test]
fn literals_and_identifier_copies_resolve_to_text() {
    for initializer in ["10", "-1", "\"done\"", "\"50%\"", "\"a/b\"", "copied"] {
        assert_eq!(
            value_resolution(initializer),
            BindingValueResolution::ResolvedToText(initializer.to_string()),
            "initializer `{initializer}` is a bare value copy"
        );
    }
}

#[test]
fn supports_comparison_boolean_and_match_positions() {
    let cases = [
        ("if end == start {", PredicateOperandSide::Left),
        ("if start == end {", PredicateOperandSide::Right),
        ("if end != start {", PredicateOperandSide::Left),
        ("if start >= end {", PredicateOperandSide::Right),
        ("while end > limit {", PredicateOperandSide::Left),
        ("if end {", PredicateOperandSide::Boolean),
        ("else if end {", PredicateOperandSide::Boolean),
        ("match end {", PredicateOperandSide::MatchScrutinee),
        ("if other && end == start {", PredicateOperandSide::Left),
        (
            "if start == end || unrelated {",
            PredicateOperandSide::Right,
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(
            direct_predicate_operand(line, "end"),
            Some(expected),
            "operand position mismatch for `{line}`"
        );
    }
}

#[test]
fn field_paths_and_longer_identifiers_never_relate() {
    assert_eq!(
        direct_predicate_operand("if self.end == start {", "end"),
        None
    );
    assert_eq!(
        direct_predicate_operand("if endpoint == start {", "end"),
        None
    );
    assert_eq!(
        direct_predicate_operand("if end_two == start {", "end"),
        None
    );
    assert_eq!(direct_predicate_operand("if start == rend {", "end"), None);
}

// Strict direct-operand semantics (#3294 review): a method
// receiver, a composite expression operand, and a call or index
// interior are never predicate uses.
#[test]
fn receivers_composites_and_call_interiors_never_relate() {
    assert_eq!(direct_predicate_operand("if end.is_empty() {", "end"), None);
    assert_eq!(direct_predicate_operand("match end.kind() {", "end"), None);
    assert_eq!(direct_predicate_operand("if end + 1 == 2 {", "end"), None);
    assert_eq!(
        direct_predicate_operand("if map.get(&end) < limit {", "end"),
        None
    );
    assert_eq!(direct_predicate_operand("if f(a == end, b) {", "end"), None);
    // A reference or dereference of the binding is still direct.
    assert_eq!(
        direct_predicate_operand("if *end == 2 {", "end"),
        Some(PredicateOperandSide::Left)
    );
    assert_eq!(
        direct_predicate_operand("if ready && end {", "end"),
        Some(PredicateOperandSide::Boolean)
    );
}

#[test]
fn sibling_function_use_never_relates() -> Result<(), String> {
    // The wiring scopes the resolver to the owner function of the
    // changed line (`find_owner_function`), so a same-named binding
    // in a sibling function is never even scanned. This pins the
    // owner-scoped body's outcome; the end-to-end sibling control
    // lives in the #3294 fixtures.
    let body = "pub fn first(input: &str) -> &str {\n    let end = 1;\n    input\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(blocked_scope(&resolution)?, BindingUseScope::NoPredicateUse);
    Ok(())
}

#[test]
fn inner_scope_shadowing_blocks_later_uses() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let end = 1;\n    {\n        let end = 2;\n        end == 3\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ShadowedBeforeUse
    );
    Ok(())
}

#[test]
fn destructuring_rebind_blocks_later_uses() -> Result<(), String> {
    let body = "pub fn f(pair: (usize, usize)) -> bool {\n    let end = 1;\n    let (end, other) = pair;\n    end == other\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ShadowedBeforeUse
    );
    Ok(())
}

#[test]
fn reassignment_blocks_later_uses() -> Result<(), String> {
    let body =
        "pub fn f() -> bool {\n    let mut end = 1;\n    end = compute();\n    end == 3\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ReassignedBeforeUse
    );
    Ok(())
}

#[test]
fn compound_reassignment_blocks_later_uses() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let mut end = 1;\n    end += 1;\n    end == 3\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ReassignedBeforeUse
    );
    Ok(())
}

#[test]
fn use_before_reassignment_still_relates() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let mut end = 1;\n    if end == 2 { }\n    end = 5;\n    end == 9\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 1, "only the pre-reassignment use relates");
    assert_eq!(uses[0].predicate_line, 3);
    Ok(())
}

#[test]
fn closure_use_fails_closed() -> Result<(), String> {
    // The comparison inside the foreign closure initializer is not
    // a direct use, and pipes on the line block any candidate.
    let body = "pub fn f() -> bool {\n    let end = 1;\n    let check = |other: usize| end == other;\n    check(2)\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(blocked_scope(&resolution)?, BindingUseScope::NoPredicateUse);
    Ok(())
}

#[test]
fn closure_pipes_on_the_use_line_block_it() -> Result<(), String> {
    let body =
        "pub fn f() -> bool {\n    let end = 1;\n    if end == 2 { sink(|c| c); }\n    true\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ClosureCaptureUnsupported
    );
    Ok(())
}

#[test]
fn macro_use_fails_closed() -> Result<(), String> {
    // A comparison inside macro parentheses is not a direct use;
    // the macro blocker fires for a statement-level use on a line
    // that also invokes a macro.
    let body =
        "pub fn f() -> bool {\n    let end = 1;\n    if end == 2 { ensure!(true); }\n    true\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::MacroExpansionUnsupported
    );
    Ok(())
}

// `!(` negation is not a macro invocation; the negated (grouped)
// comparison is simply not a direct operand and fails closed
// without the wrong blocker.
#[test]
fn negated_grouped_comparison_is_not_a_macro() -> Result<(), String> {
    assert!(!is_macro_invocation_line("if !(end == start) {"));
    let body = "pub fn f() -> bool {\n    let end = 1;\n    if !(end == 2) {\n        true\n    } else {\n        false\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(blocked_scope(&resolution)?, BindingUseScope::NoPredicateUse);
    Ok(())
}

// A changed declaration inside an inner block ends with the block:
// a later same-named outer binding's use never relates to it.
#[test]
fn block_scope_exit_ends_the_live_span() -> Result<(), String> {
    let body = "pub fn f(flag: bool) -> bool {\n    let end = 1;\n    {\n        let end = 2;\n        flag\n    }\n    end == 4\n}\n";
    // The changed declaration is the inner `let end = 2;` (line 4);
    // the later `end == 4` belongs to the outer binding.
    let resolution = resolve_end(body, 4);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ScopeExitedBeforeUse
    );
    Ok(())
}

#[test]
fn comment_and_string_mentions_never_relate() -> Result<(), String> {
    let body =
        "// let end = 1;\nlet end = 1;\n// if end == start { }\nlet label = \"if end == start\";\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(blocked_scope(&resolution)?, BindingUseScope::NoPredicateUse);
    Ok(())
}

#[test]
fn if_let_pattern_rebind_blocks_later_uses() -> Result<(), String> {
    // `if let Some(end) = opt` binds its own `end`: it is a re-bind,
    // never a boolean use of the changed binding.
    let body = "pub fn f(opt: Option<usize>) -> bool {\n    let end = 1;\n    if let Some(end) = opt {\n        end == 3\n    } else {\n        false\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ShadowedBeforeUse
    );
    Ok(())
}

// The rustfmt shape `} else if let Some(end) = opt {` re-binds
// its pattern variable: the leading `}` must not hide the pattern.
#[test]
fn else_if_let_pattern_rebind_blocks_later_uses() -> Result<(), String> {
    let body = "pub fn f(opt: Option<usize>) -> bool {\n    let end = 1;\n    if opt.is_none() {\n        false\n    } else if let Some(end) = opt {\n        end == 3\n    } else {\n        false\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ShadowedBeforeUse
    );
    Ok(())
}

#[test]
fn for_loop_pattern_rebind_blocks_later_uses() -> Result<(), String> {
    let body = "pub fn f(items: &[usize]) -> bool {\n    let end = 1;\n    for end in items {\n        end == 3\n    }\n    false\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ShadowedBeforeUse
    );
    Ok(())
}

#[test]
fn foreign_if_let_keeps_outer_binding_live() -> Result<(), String> {
    // `if let Some(other)` re-binds `other`, not `end`: the later
    // use of `end` still relates.
    let body = "pub fn f(opt: Option<usize>) -> bool {\n    let end = 1;\n    if let Some(other) = opt {\n        other == 3\n    }\n    end == 4\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 1);
    assert_eq!(uses[0].predicate_line, 6);
    Ok(())
}

// #3294 review finding 1 (blocker): shift operators are not
// comparisons — `flags << end` on a call or assignment line must
// never read as a predicate use of the binding.
#[test]
fn shift_operands_never_relate() -> Result<(), String> {
    let shapes = [
        "pub fn f(flags: u32, sink: &mut u32) {\n    let end = 1;\n    sink(flags << end);\n}\n",
        "pub fn f(flags: u32, sum: &mut u32) {\n    let end = 1;\n    *sum += flags << end;\n}\n",
    ];
    for body in shapes {
        let resolution = resolve_end(body, 2);
        assert_eq!(
            blocked_scope(&resolution)?,
            BindingUseScope::NoPredicateUse,
            "shift operand must not relate: {body}"
        );
    }
    // A shift inside a real comparison whose operand is the
    // composite `(1 << end)` is not a direct identifier operand:
    // strict semantics fail closed.
    assert_eq!(direct_predicate_operand("if (1 << end) > 2 {", "end"), None);
    Ok(())
}

// #3294 review finding 2: a closure body opened on a previous line
// is a no-use region; the captured use never relates.
#[test]
fn multiline_closure_body_never_relates() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let end = 1;\n    let check = |other: usize| {\n        end == other\n    };\n    check(2)\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::NoPredicateUse,
        "a use inside the closure body must not relate"
    );
    Ok(())
}

#[test]
fn closure_local_shadow_does_not_end_outer_liveness() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let end = 1;\n    let check = |x: usize| {\n        let end = 2;\n        end == 2\n    };\n    end == 3\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 1, "only the post-closure outer use relates");
    assert_eq!(uses[0].predicate_line, 7);
    Ok(())
}

// #3294 review finding 3: a nested item is a separate binding
// scope; its parameters and locals never relate.
#[test]
fn nested_function_body_never_relates() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let end = 1;\n    fn inner(end: usize) -> bool {\n        end == 3\n    }\n    inner(end)\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::NoPredicateUse,
        "nested item parameters are a different binding"
    );
    Ok(())
}

// #3294 review finding 5: a comparison inside a foreign `let`'s
// multi-line initializer is a continuation line, not a use.
#[test]
fn foreign_let_multiline_initializer_never_relates() -> Result<(), String> {
    let body = "pub fn f(wrap: fn(bool) -> bool) -> bool {\n    let end = 1;\n    let other = wrap(\n        end == 3\n    );\n    other\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::NoPredicateUse,
        "continuation lines inside foreign parens are not use sites"
    );
    Ok(())
}

// #3294 review finding 6: bit operations in the initializer are
// unresolved operations, not resolved text.
#[test]
fn bit_operation_initializers_stay_unresolved() {
    let cases = [("flags & mask", "&"), ("1 << shift", "<<"), ("x | y", "|")];
    for (initializer, operation) in cases {
        assert_eq!(
            value_resolution(initializer),
            BindingValueResolution::Unresolved {
                earliest_operation: operation.to_string()
            },
            "initializer `{initializer}` must stay unresolved"
        );
    }
}

// A single `|` between operands is a bitwise OR, not a closure
// pipe — but the composite `a | end` is not a direct comparison
// operand either, so the shape fails closed on both readings.
#[test]
fn bitwise_or_in_condition_is_not_a_closure() -> Result<(), String> {
    assert_eq!(direct_predicate_operand("if a | end == b {", "end"), None);
    let body = "pub fn f(a: u8, b: u8) -> bool {\n    let end = 1;\n    if a | end == b {\n        true\n    } else {\n        false\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(blocked_scope(&resolution)?, BindingUseScope::NoPredicateUse);
    Ok(())
}

#[test]
fn modulo_reassignment_ends_liveness() -> Result<(), String> {
    let body = "pub fn f() -> bool {\n    let mut end = 7;\n    end %= 2;\n    end == 3\n}\n";
    let resolution = resolve_end(body, 2);
    assert_eq!(
        blocked_scope(&resolution)?,
        BindingUseScope::ReassignedBeforeUse
    );
    Ok(())
}

#[test]
fn brace_leading_else_if_still_relates() {
    assert_eq!(
        direct_predicate_operand("} else if end {", "end"),
        Some(PredicateOperandSide::Boolean)
    );
}

// The unit of relation is the predicate use line: the same
// binding appearing twice in one predicate statement yields one
// relation naming that statement, not two occurrences of the same
// line and text (#3294 review: deterministic by design).
#[test]
fn duplicated_operand_on_one_line_yields_one_relation() -> Result<(), String> {
    let body = "pub fn f(start: usize) -> bool {\n    let end = 1;\n    if end == start || end == start {\n        true\n    } else {\n        false\n    }\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 1);
    assert_eq!(
        uses[0].predicate_expression,
        "if end == start || end == start {"
    );
    Ok(())
}

#[test]
fn two_predicate_uses_stay_separately_identifiable() -> Result<(), String> {
    let body = "pub fn f() -> usize {\n    let end = 1;\n    if end == 2 { }\n    if end != 3 { }\n    end\n}\n";
    let resolution = resolve_end(body, 2);
    let uses = direct_uses(&resolution)?;
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[0].predicate_line, 3);
    assert_eq!(uses[0].predicate_expression, "if end == 2 { }");
    assert_eq!(uses[1].predicate_line, 4);
    assert_eq!(uses[1].predicate_expression, "if end != 3 { }");
    Ok(())
}

// ---- #14096: the per-line operand scan is linear and unchanged ----

/// The operand scan as it was before #14096: every operator re-read
/// the line prefix for brackets and split the line suffix on `&&`.
/// Kept as the oracle for the single-pass scan.
fn reference_operator_operand(line: &str, binding: &str) -> Option<PredicateOperandSide> {
    fn has_unclosed_group_before(text: &str) -> bool {
        let mut depth = 0isize;
        for character in text.chars() {
            match character {
                '(' | '[' => depth += 1,
                ')' | ']' => depth -= 1,
                _ => {}
            }
        }
        depth > 0
    }
    fn operand_before(text: &str) -> Option<&str> {
        let after_and = text.rsplit("&&").next().unwrap_or(text);
        let after_or = after_and.rsplit("||").next().unwrap_or(after_and);
        let boundary = after_or
            .rfind(['(', '[', '{', ','])
            .map(|at| (at, after_or.as_bytes()[at] as char));
        let segment = match boundary {
            Some((_, '(' | '[')) => return None,
            Some((at, _)) => &after_or[at + 1..],
            None => after_or,
        };
        if segment.contains(['(', ')', '[', ']', ',']) {
            return None;
        }
        Some(segment)
    }
    fn operand_after(text: &str) -> Option<&str> {
        let before_and = text.split("&&").next().unwrap_or(text);
        let before_or = before_and.split("||").next().unwrap_or(before_and);
        let cut = before_or
            .find(['(', '[', ')', ']', '{', ','])
            .unwrap_or(before_or.len());
        let segment = &before_or[..cut];
        if segment.contains(['(', ')', '[', ']', ',']) {
            return None;
        }
        Some(segment)
    }
    let head = strip_control_keywords(strip_leading_closing_and_else(line));
    for operator in COMPARISON_OPERATORS {
        let mut search = 0;
        while let Some(offset) = head[search..].find(operator) {
            let at = search + offset;
            if is_shift_operator_half(head, at, operator) || has_unclosed_group_before(&head[..at])
            {
                search = at + operator.len();
                continue;
            }
            if operand_is_binding(operand_before(&head[..at]), binding) {
                return Some(PredicateOperandSide::Left);
            }
            if operand_is_binding(operand_after(&head[at + operator.len()..]), binding) {
                return Some(PredicateOperandSide::Right);
            }
            search = at + operator.len();
        }
    }
    None
}

/// The comparison-operator answer of the production scan: `Left` or
/// `Right` only. The boolean-control and match-scrutinee answers come
/// from code #14096 left alone.
fn operator_operand(line: &str, binding: &str) -> Option<PredicateOperandSide> {
    direct_predicate_operand(line, binding).filter(|side| {
        matches!(
            side,
            PredicateOperandSide::Left | PredicateOperandSide::Right
        )
    })
}

/// Line fragments that steer every branch of the operand scan: the
/// binding, look-alikes, each operator, shifts, group characters and
/// both boolean separators, including runs that overlap (`&&&`, `|||`).
const SCAN_FRAGMENTS: &[&str] = &[
    "end", "end", "end", "endpoint", "self.end", "start", "1", " ", " ", "&", "*", "&&", "||",
    "&&&", "|||", "|", "==", "!=", "<=", ">=", "<", ">", "<<", ">>", "=>", "->", "(", ")", "[",
    "]", "{", "}", ",", ";", "é", "if ", "match ", "} else ", "!", ".",
];

proptest::proptest! {
    #![proptest_config(proptest::test_runner::Config {
        cases: 4_000,
        failure_persistence: None,
        ..proptest::test_runner::Config::default()
    })]

    #[test]
    fn single_pass_operand_scan_matches_the_per_operator_rescan(
        picks in proptest::collection::vec(0usize..SCAN_FRAGMENTS.len(), 0..40)
    ) {
        let line: String = picks.iter().map(|pick| SCAN_FRAGMENTS[*pick]).collect();
        // A boolean-control or match answer hides nothing here: both
        // sides are compared on the operator answer alone, and the
        // production function returns an operator answer first.
        proptest::prop_assert_eq!(
            operator_operand(&line, "end"),
            reference_operator_operand(&line, "end"),
            "line: {:?}", line
        );
    }
}

/// The generated lines must reach each answer, or the differential
/// property above could pass on `None == None` alone.
#[test]
fn scan_fragments_reach_every_operator_answer() {
    for (line, expected) in [
        ("if end == start {", Some(PredicateOperandSide::Left)),
        ("if start<=&end&&start {", Some(PredicateOperandSide::Right)),
        ("if start||end>1,start {", Some(PredicateOperandSide::Left)),
        ("f(start) != end || 1 {", Some(PredicateOperandSide::Right)),
        ("if f(end == start) {", None),
        ("if start &&& end == 1 {", Some(PredicateOperandSide::Left)),
        ("if start ||| end == 1 {", Some(PredicateOperandSide::Left)),
        ("if (start) end == 1 {", None),
        ("if start == end(1) {", Some(PredicateOperandSide::Right)),
        ("if start, end >= é {", Some(PredicateOperandSide::Left)),
    ] {
        assert_eq!(operator_operand(line, "end"), expected, "{line}");
        assert_eq!(
            reference_operator_operand(line, "end"),
            expected,
            "reference: {line}"
        );
    }
}

/// The #14096 regression input: `links` nested match arms on one line.
/// The per-operator rescan read the line prefix and suffix once for
/// every `>` (two per link): 18 seconds for 20,000 links in a release
/// build. The single-pass scan answers in milliseconds, so the
/// deadline leaves three orders of magnitude for a slow runner while
/// the old scan misses it. The trailing comparison proves the scan
/// still reads the whole line.
#[test]
fn operand_scan_stays_linear_on_a_long_line() {
    let links = 20_000;
    let mut line = "match a { 0 => 0, _ => ".repeat(links);
    assert_eq!(line.matches('>').count(), links * 2, "fixture shape");
    let started = std::time::Instant::now();
    assert_eq!(direct_predicate_operand(&line, "end"), None);
    line.push_str("start == end {");
    assert_eq!(
        direct_predicate_operand(&line, "end"),
        Some(PredicateOperandSide::Right)
    );
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_secs(10),
        "operand scan took {elapsed:?} on a {} byte line",
        line.len()
    );
}
