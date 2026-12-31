//! Unit tests for the exact-message payload reader (#17576).

use super::*;

/// The changed line is the owner's only throw site, so no other site can
/// throw the pinned message (#18868).
fn credits(text: &str, old: &str, new: &str) -> bool {
    let owner = format!("function f (a) {{\n{new}\n}}");
    credits_in(text, old, new, &owner)
}

fn credits_in(text: &str, old: &str, new: &str, owner: &str) -> bool {
    let facts =
        ErrorChangeFacts::read(Some(old), new).with_owner_source(Some(owner), &[], new, None, None);
    exact_message_payload_credits(text, &facts)
}

#[test]
fn another_site_that_may_throw_the_pinned_message_withholds_the_credit() {
    // #18868 on the #17576 payload forms: the test can pass on both
    // versions by reaching the other site.
    let (old, new) = (
        "    throw new TypeError('invalid media type')",
        "    throw new TypeError('invalid media-type')",
    );
    let owner_with = |other: &str| format!("function f (a) {{\n  if (a) {other}\n{new}\n}}");
    for payload in [
        "new TypeError('invalid media type')",
        "{ message: 'invalid media type' }",
        "{ instanceOf: TypeError, message: 'invalid media type' }",
    ] {
        let same = owner_with("throw new TypeError('invalid media type')");
        assert!(!credits_in(payload, old, new, &same), "{payload}");
        let unread = owner_with("throw wrap(a)");
        assert!(!credits_in(payload, old, new, &unread), "{payload}");
        let distinct = owner_with("throw new TypeError('no header')");
        assert!(credits_in(payload, old, new, &distinct), "{payload}");
        let helper = owner_with("fail('invalid media type')");
        assert!(!credits_in(payload, old, new, &helper), "{payload}");
    }
}

#[test]
fn a_builtin_error_instance_pins_name_and_message() {
    assert_eq!(
        pinned_error("new TypeError('bad')"),
        Some(PinnedError {
            message: "bad".to_string(),
            class: ClassCheck::Name("TypeError".to_string()),
        })
    );
    // A user class may rewrite its message; no message is pinned.
    assert_eq!(pinned_error("new ParseError('bad')"), None);
    // `new Error()` and extra arguments are other shapes.
    assert_eq!(pinned_error("new Error()"), None);
    assert_eq!(pinned_error("new Error('bad', { cause })"), None);
}

#[test]
fn an_object_reads_its_message_and_class_check() {
    assert_eq!(
        pinned_error("{ instanceOf: TypeError, message: 'bad' }"),
        Some(PinnedError {
            message: "bad".to_string(),
            class: ClassCheck::InstanceOf("TypeError".to_string()),
        })
    );
    assert_eq!(
        pinned_error("{ name: 'RangeError', message: 'bad' }").map(|pinned| pinned.class),
        Some(ClassCheck::Name("RangeError".to_string()))
    );
    assert_eq!(
        pinned_error("{ message: 'bad' }").map(|pinned| pinned.class),
        Some(ClassCheck::None)
    );
    // No message pinned: nothing to read.
    assert_eq!(pinned_error("{ instanceOf: TypeError }"), None);
}

#[test]
fn a_message_change_credits_only_a_separating_message() {
    let (old, new) = (
        "    throw new TypeError('invalid media type')",
        "    throw new TypeError('invalid media-type')",
    );
    assert!(credits("new TypeError('invalid media type')", old, new));
    assert!(credits("new TypeError('invalid media-type')", old, new));
    assert!(credits(
        "{ instanceOf: TypeError, message: 'invalid media type' }",
        old,
        new
    ));
    assert!(!credits("new TypeError('unrelated')", old, new));
    // The thrown class is `TypeError` on both sides: a `RangeError`
    // instance fails on both, so it does not discriminate.
    assert!(!credits("new RangeError('invalid media type')", old, new));
    // AVA `instanceOf` a sibling class fails on both versions too;
    // `instanceOf: Error` holds for both and leaves the message to decide.
    assert!(!credits(
        "{ instanceOf: RangeError, message: 'invalid media type' }",
        old,
        new
    ));
    assert!(credits(
        "{ instanceOf: Error, message: 'invalid media type' }",
        old,
        new
    ));
    // A built-in `TypeError` is no instance of a user class: that check
    // fails on both versions. Every error is an `Object`.
    assert!(!credits(
        "{ instanceOf: ParseError, message: 'invalid media type' }",
        old,
        new
    ));
    assert!(credits(
        "{ instanceOf: Object, message: 'invalid media type' }",
        old,
        new
    ));
}

#[test]
fn a_full_message_against_a_template_with_the_same_holes_credits() {
    let old = "    throw new ReferenceError(`No item with the id \"${id}\" exists.`);";
    let new = "    throw new ReferenceError(`No item with the id \"${id}\" exists here.`);";
    assert!(credits(
        "{ name: 'ReferenceError', message: 'No item with the id \"b\" exists.' }",
        old,
        new
    ));
    assert!(credits(
        "new ReferenceError('No item with the id \"b\" exists.')",
        old,
        new
    ));
    // A message neither version can produce separates nothing.
    assert!(!credits("{ message: 'No item exists.' }", old, new));
}

#[test]
fn a_class_swap_with_the_same_message_credits_only_a_class_check() {
    let (old, new) = (
        "    throw new TypeError('invalid media type')",
        "    throw new RangeError('invalid media type')",
    );
    // `{ message }` alone passes on both versions.
    assert!(!credits("{ message: 'invalid media type' }", old, new));
    assert!(credits("new TypeError('invalid media type')", old, new));
    assert!(credits(
        "{ name: 'RangeError', message: 'invalid media type' }",
        old,
        new
    ));
    assert!(credits(
        "{ instanceOf: TypeError, message: 'invalid media type' }",
        old,
        new
    ));
    // `instanceOf Error` holds for both built-in classes.
    assert!(!credits(
        "{ instanceOf: Error, message: 'invalid media type' }",
        old,
        new
    ));
}

#[test]
fn a_change_before_the_throw_site_keeps_the_message_reading() {
    // The guard on the throw's own line changes; the thrown error does not.
    assert!(credits(
        "{ message: 'bad' }",
        "  if (a) throw new TypeError('bad');",
        "  if (b) throw new TypeError('bad');"
    ));
}

/// A built-in class swap carries the same message on both versions (#17989):
/// a payload without a class check reads alike on both and earns no credit.
/// Pins main's class-only rule on this arm after the #17576 merge.
#[test]
fn a_builtin_class_only_swap_never_credits_a_payload_without_a_class_check() {
    let old = "throw new RangeError(\"bad\");";
    let new = "throw new TypeError('bad');";
    assert!(ErrorChangeFacts::read(Some(old), new).builtin_class_only);
    assert!(!credits("{ message: 'bad' }", old, new));
    assert!(credits("{ name: 'TypeError', message: 'bad' }", old, new));
    assert!(credits("new TypeError('bad')", old, new));
    // A `name` neither side carries fails on both versions.
    assert!(!credits(
        "{ name: 'SyntaxError', message: 'bad' }",
        old,
        new
    ));
}

/// A same-class rewrite that keeps the thrown message (`"a b"` to `"a " +
/// "b"`) keeps the existing reading for a `{ message }` payload, which still
/// pins the line's mutants (verdict corpus `nodetest-charge-rejects-message`).
#[test]
fn a_same_class_message_rewrite_keeps_the_message_payload_reading() {
    let old = "throw new Error(\"charge must be positive\");";
    let new = "throw new Error(\"charge must be \" + \"positive\");";
    assert!(credits("{ message: 'charge must be positive' }", old, new));
    assert!(credits("new Error('charge must be positive')", old, new));
}

#[test]
fn a_new_throw_of_another_message_is_not_the_error_a_check_saw() {
    // #22811: the check passes with the new line, so its error came from
    // another site.
    let credits = |payload: &str, line: &str, owner: &str| {
        let facts = ErrorChangeFacts::read(None, line).with_owner_source(
            Some(owner),
            &[],
            line,
            None,
            None,
        );
        exact_message_payload_credits(payload, &facts)
    };
    let line = "    throw new RangeError('negative')";
    let owner = format!("function f (a) {{\n  if (a) {{\n{line}\n  }}\n  return size\n}}");
    for (payload, same) in [
        ("{ message: 'negative' }", true),
        ("new RangeError('negative')", true),
        ("{ message: 'closed' }", false),
        ("new Error('closed')", false),
        // The whole message is compared, not a part of it.
        ("{ message: 'nega' }", false),
    ] {
        assert_eq!(credits(payload, line, &owner), same, "{payload}");
    }
    let closed = "{ message: 'closed' }";
    // An owner that catches can give the error another message.
    let caught = owner.replace("return size", "try { go() } catch (e) { fail(e) }");
    assert!(credits(closed, line, &caught));
    // A user class can build another text, and a template is not read.
    for line in [
        "throw new LimitError('negative')",
        "throw new Error(`${a} negative`)",
    ] {
        assert!(
            credits(closed, line, &format!("function f (a) {{\n{line}\n}}")),
            "{line}"
        );
    }
}
