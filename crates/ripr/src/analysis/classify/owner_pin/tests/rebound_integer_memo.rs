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

/// Same index, same owner id and span, equal body length: replacing `u16`
/// with the locally rebound `u32` must not be answered from the candidate's
/// entry (review handoff on #17191 against the span-and-length key of #17192).
#[test]
fn equal_length_baseline_uses_its_own_rebound_integer_answer() -> Result<(), String> {
    let index = index(&[(LIB, "type u32 = u8;\npub fn value() -> u16 { 1 }\n")]);
    let candidate = index
        .functions()
        .iter()
        .find(|function| function.name == "value")
        .ok_or("value indexed")?;
    assert!(!owner_uses_rebound_integer_name(candidate, &index));

    let mut baseline = candidate.clone();
    baseline.body = candidate.body.as_str().replacen("u16", "u32", 1).into();
    assert_ne!(candidate.body, baseline.body);
    assert_eq!(candidate.body.len(), baseline.body.len());
    assert!(owner_uses_rebound_integer_name(&baseline, &index));
    assert!(!owner_uses_rebound_integer_name(candidate, &index));
    Ok(())
}
