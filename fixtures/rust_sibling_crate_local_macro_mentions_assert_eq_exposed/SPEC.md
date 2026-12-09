# Fixture: rust_sibling_crate_local_macro_mentions_assert_eq_exposed

Spec: RIPR-SPEC-0108

Additional contract: #17332; #17412 (real-repo honesty pairs, 2026-12-08).

## Given

A two-member workspace. `core_fx::scale(x)` changes `x * 2` to `x * 3`, and
its unit test asserts `assert_eq!(super::scale(3), 9)`. A sibling crate `fz`
defines a local `macro_rules! fuzz_case` and invokes it with a body that
mentions `assert_eq!`.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `exposed`. A macro in another crate cannot rebind `assert_eq!`
inside `core_fx`'s own tests. #17332 tracks the variant where the sibling
invokes a path-qualified external macro (`libfuzzer_sys::fuzz_target!`), which
drops the credit to `static_unknown` today; a fix must keep this one exposed.

The honesty corpus holds this as a `must_stay_exposed` control. Its paired
fixture `rust_sibling_crate_local_macro_agreeing_input_weak` is the other half
of the case.

## Must Not

- Refuse `assert_eq!` credit because some other crate's macro arguments mention `assert_eq`.
- Infer a runtime mutation result from static evidence.
