use super::*;

const CHANGED: &str = "throw new TypeError('invalid media-type')";

fn owner(first_throw: &str) -> String {
    format!(
        "function parse (header) {{\n  if (header.length === 0) {{\n    {first_throw}\n  }}\n  if (!header.includes('/')) {{\n    {CHANGED}\n  }}\n  return header.toLowerCase()\n}}"
    )
}

#[test]
fn another_throw_of_the_pinned_message_is_read_outside_the_changed_line() {
    let same =
        OtherSiteMessages::read(&owner("throw new TypeError('invalid media type')"), CHANGED);
    assert!(same.may_produce("invalid media type"));
    // The changed line itself is skipped: its new message is not "another site".
    assert!(!same.may_produce("invalid media-type"));

    let other = OtherSiteMessages::read(&owner("throw new TypeError('empty media type')"), CHANGED);
    assert!(!other.may_produce("invalid media type"));
    assert!(other.may_produce("empty media type"));
}

#[test]
fn joined_templated_and_unread_messages_count_as_other_sites() {
    let joined = OtherSiteMessages::read(
        &owner("throw new TypeError('invalid ' + 'media type')"),
        CHANGED,
    );
    assert!(joined.may_produce("invalid media type"));

    let templated = OtherSiteMessages::read(
        &owner("throw new TypeError(`invalid ${kind} type`)"),
        CHANGED,
    );
    assert!(templated.may_produce("invalid media type"));
    assert!(!templated.may_produce("bad media"));

    // A line ripr cannot tokenize is searched as raw text.
    let unread = OtherSiteMessages::read(
        &owner("throw new TypeError(`invalid media type\\x"),
        CHANGED,
    );
    assert!(unread.may_produce("invalid media type"));
}

#[test]
fn an_identical_second_copy_of_the_changed_line_is_still_another_site() {
    let source = format!("function f (a) {{\n  if (a) {CHANGED}\n  {CHANGED}\n}}");
    let messages = OtherSiteMessages::read(&source, CHANGED);
    // The bare copy is the changed line; the guarded copy is another site
    // throwing the same new message.
    assert!(messages.may_produce("invalid media-type"));
}
