# Fixture: rust_tuple_pattern_receiver_other_element_not_owner

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17397

## Given

`Sender::room` changes as in the other half, and `Receiver` also declares a `room` method that is not changed.
The integration test binds `let (_s, r) = bounded::<i32>(3);` and asserts `r.room() == 3`, a call on the
tuple's second element.

The authored crate compiles. Its one test passes on the old tree and on the new tree (`cargo test` on
both), so the test does not tell the two apart.

## When

```bash
cargo xtask fixtures rust_tuple_pattern_receiver_other_element_not_owner
```

## Then

The `return_value` finding is not `exposed` (it reads `reachable_unrevealed` today) and `room_starts_full` is
not a direct owner call: `r` is a `Receiver`.

`rust_tuple_pattern_receiver_owner_element_exposed` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:3dc0b7f1 -> reachable_unrevealed
```

## Must Not

- Credit a same-named method on the tuple's other element as a call of the changed owner.
- Claim from static evidence that the test catches the change.
