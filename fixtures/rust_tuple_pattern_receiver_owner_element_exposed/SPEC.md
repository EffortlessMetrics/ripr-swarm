# Fixture: rust_tuple_pattern_receiver_owner_element_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0001
Issue: #17397

## Given

`Sender::room` changes from `self.cap - self.items.len()` to that value plus one. `bounded` returns the tuple
`(Sender<T>, Receiver<T>)`. The integration test binds `let (s, _r) = bounded::<i32>(3);` and asserts
`s.room() == 4`.

The authored crate compiles. Its one test fails on the old tree and passes on the new tree (`cargo test`
on both), so the test does tell the two apart.

## When

```bash
cargo xtask fixtures rust_tuple_pattern_receiver_owner_element_exposed
```

## Then

The `return_value` finding reads `exposed`, with `room_starts_full` as a direct owner call: the tuple pattern's
first element is typed `Sender` from the declared return type of `bounded`.

`rust_tuple_pattern_receiver_other_element_not_owner` is the other half of the pair.

Expected class (checked against `expected/check.json` by
`check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.rs:return_value:3dc0b7f1 -> exposed
```

## Must Not

- Lose the direct owner call because the receiver is bound by a tuple pattern.
- Claim from static evidence that the test catches the change.
