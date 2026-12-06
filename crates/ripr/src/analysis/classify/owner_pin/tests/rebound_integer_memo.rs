use super::*;

/// #13577: the rebound-integer use check is answered once per owner body.
/// A second owner on the same span with a different body (a re-read file)
/// is checked again instead of inheriting the first answer.
#[test]
fn rebound_integer_use_is_memoized_per_owner_body() -> Result<(), String> {
    let index = index(&[(
        LIB,
        "type u32 = u8;\npub fn uses() -> u32 { 1 }\npub fn other() -> bool { true }\n",
    )]);
    let owner = |name: &str| {
        index
            .functions()
            .iter()
            .find(|function| function.name == name)
            .cloned()
            .ok_or(format!("{name} indexed"))
    };
    let (uses, other) = (owner("uses")?, owner("other")?);
    for _ in 0..3 {
        assert!(owner_uses_rebound_integer_name(&uses, &index));
        assert!(!owner_uses_rebound_integer_name(&other, &index));
    }
    let entries = |index: &RustIndex| {
        index
            .call_identity_memos
            .rebound_integer_use_by_owner
            .borrow()
            .values()
            .map(Vec::len)
            .sum::<usize>()
    };
    assert_eq!(entries(&index), 2, "one entry per owner body");

    let mut edited = uses.clone();
    edited.body = "pub fn uses() -> bool { true }".into();
    assert!(!owner_uses_rebound_integer_name(&edited, &index));
    assert!(owner_uses_rebound_integer_name(&uses, &index));
    assert_eq!(
        entries(&index),
        3,
        "a different body on the span is its own entry"
    );
    Ok(())
}
