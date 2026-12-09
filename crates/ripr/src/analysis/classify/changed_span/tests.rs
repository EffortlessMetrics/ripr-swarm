#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::changed_span"))]
use super::*;

fn covering(after: &str, before: &str) -> Option<String> {
    ChangedSpan::of(after, Some(before)).map(|span| span.covering.text().to_string())
}

#[test]
fn the_span_is_the_smallest_node_around_the_differing_text() {
    let tail = |fee: &str| format!("lines.iter().map(|l| l.cents).sum::<u64>() + {fee}");
    assert_eq!(
        covering(&tail("25 * 2"), &tail("50")).as_deref(),
        Some("25 * 2")
    );
    assert_eq!(
        covering(&tail("25 * 2"), &format!("{};", tail("50"))).as_deref(),
        Some("25 * 2"),
        "a trailing `;` and spacing are not part of the change"
    );
    // A change inside the closure covers the closure's body.
    let inside = covering(
        "lines.iter().map(|l| l.cents + 1).sum::<u64>()",
        "lines.iter().map(|l| l.cents + 2).sum::<u64>()",
    );
    assert_eq!(inside.as_deref(), Some("1"));
    // A final `return` on either side is not part of the change.
    assert_eq!(
        covering(&format!("return {};", tail("51")), &tail("50")).as_deref(),
        Some("51")
    );
}

#[test]
fn a_closure_is_seen_only_around_or_inside_the_change() {
    let span = |after: &str, before: &str| ChangedSpan::of(after, Some(before));
    let outside = span(
        "it.map(|l| l.cents).sum::<u64>() + 51",
        "it.map(|l| l.cents).sum::<u64>() + 50",
    );
    assert!(outside.is_some_and(|span| !span.under_closure()));
    let inside = span(
        "it.map(|l| l.cents + 1).sum::<u64>()",
        "it.map(|l| l.cents + 2).sum::<u64>()",
    );
    assert!(inside.is_some_and(|span| span.under_closure()));
    // The change replaces a closure-free operand with a closure call.
    let holds = span(
        "it.map(|l| l.cents).sum::<u64>() + (|| 50)()",
        "it.map(|l| l.cents).sum::<u64>() + 50",
    );
    assert!(holds.is_some_and(|span| span.under_closure()));
    // `||` is an operator, not a closure.
    let operator = span(
        "day % 7 == 6 || day % 7 == 0",
        "day % 7 == 0 || day % 7 == 6",
    );
    assert!(operator.is_some_and(|span| !span.under_closure()));
}

#[test]
fn the_removed_text_and_string_whitespace_are_kept() {
    let span = ChangedSpan::of(
        "it.map(|l| l.cents).sum::<u64>() + 51",
        Some("it.map(|l| l.cents).sum::<u64>() + (|| 51)()"),
    );
    assert_eq!(span.map(|span| span.removed).as_deref(), Some("(|| 51)()"));
    // Whitespace inside a string literal is part of the change.
    let strings = covering(
        "\"a  b\".len() + it.map(|l| l.cents).sum::<usize>() + 1",
        "\"a b\".len() + it.map(|l| l.cents).sum::<usize>() + 2",
    );
    assert_ne!(strings.as_deref(), Some("1"), "{strings:?}");
}

#[test]
fn no_span_without_an_old_text_or_one_tail_expression() {
    let after = "it.map(|l| l.cents).sum::<u64>() + 51";
    assert!(ChangedSpan::of(after, None).is_none());
    assert!(ChangedSpan::of(after, Some("")).is_none());
    assert!(ChangedSpan::of(after, Some(after)).is_none());
    assert!(ChangedSpan::of("let x = 1", Some("let x = 2")).is_none());
    assert!(ChangedSpan::of("a + (", Some("a + 1")).is_none());
    // A change that reaches into a comment beside the tail.
    for (after, before) in [
        (
            "it.map(|l| l.cents).sum::<u64>() + 51 /* fee v2 */",
            "it.map(|l| l.cents).sum::<u64>() + 50 /* fee v1 */",
        ),
        (
            "/* v2 */ it.map(|l| l.cents).sum::<u64>() + 51",
            "/* v1 */ it.map(|l| l.cents).sum::<u64>() + 50",
        ),
    ] {
        assert!(ChangedSpan::of(after, Some(before)).is_none(), "{after}");
    }
    // A name bound outside every closure can carry the change into one.
    for (after, before) in [
        (
            "{ let k = 3; it.map(|x| x * k).sum() }",
            "{ let k = 2; it.map(|x| x * k).sum() }",
        ),
        (
            "match 3 { k => it.map(|x| x * k).sum() }",
            "match 2 { k => it.map(|x| x * k).sum() }",
        ),
        (
            "if let Some(k) = Some(3) { it.map(|x| x * k).sum() } else { 0 }",
            "if let Some(k) = Some(2) { it.map(|x| x * k).sum() } else { 0 }",
        ),
        (
            "{ let mut t = 0; while let Some(k) = Some(3) { t = it.map(|x| x * k).sum(); break; } t }",
            "{ let mut t = 0; while let Some(k) = Some(2) { t = it.map(|x| x * k).sum(); break; } t }",
        ),
        (
            "{ for k in [3] { return it.map(|x| x * k).sum(); } 0 }",
            "{ for k in [2] { return it.map(|x| x * k).sum(); } 0 }",
        ),
    ] {
        assert!(ChangedSpan::of(after, Some(before)).is_none(), "{after}");
    }
    // A binding inside a closure stays the closure's own.
    assert!(
        ChangedSpan::of(
            "it.map(|l| { let c = l.cents; c }).sum::<u64>() + 51",
            Some("it.map(|l| { let c = l.cents; c }).sum::<u64>() + 50")
        )
        .is_some()
    );
}

#[test]
fn a_whitespace_reformat_beside_the_change_does_not_widen_the_covering_node() {
    // #7956: `fns [0](50) + g()` → `fns[0](51) + g()` must cover `51`,
    // not the indexed call. A char-level prefix stops at `fns`.
    assert_eq!(
        covering("fns[0](51) + g()", "fns [0](50) + g()").as_deref(),
        Some("51")
    );
    assert_ne!(
        covering("fns[0](51) + g()", "fns [0](50) + g()").as_deref(),
        Some("fns[0](51)")
    );
    // A reformat-only difference beside the change keeps the same
    // covering node as the compact pair.
    let compact = covering("fns[0](51) + g()", "fns[0](50) + g()");
    assert_eq!(compact.as_deref(), Some("51"));
    assert_eq!(covering("fns [0](51) + g()", "fns[0](50) + g()"), compact);
    assert_eq!(covering("fns[0](51) + g()", "fns [0](50) + g()"), compact);
    assert_eq!(covering("fns [0](51) + g()", "fns [0](50) + g()"), compact);
}
