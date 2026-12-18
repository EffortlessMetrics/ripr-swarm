# Fixture: rust_moved_threshold_returned_comparison_pin_at_new_bound (false-exposed guard: a bare returned comparison pinned only at the new threshold)

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19799

## Given

The diff moves the bare returned comparison `score >= 70` to `score >= 71`.
One test pins the owner at the new threshold:

```rust
assert_eq!(ok(71), true);
```

`score == 70` is the only input the old and the new line treat differently.
`ok(71)` is `true` on both lines, so the test passes on the old and on the
new source.

## When

`ripr check` analyzes the diff.

## Then

Both findings, the predicate and the `return_value` finding on the same line,
read `weakly_exposed`. The `return_value` finding reads its returned
comparison's same-test pairing at the separating input, as the predicate
does (#19067, #19139), so the pin on `ok(71)` is not credited.

```expected-classes
probe:src_lib.rs:predicate:77aa6a14 -> weakly_exposed
probe:src_lib.rs:return_value:fce3835a -> weakly_exposed
```

## Must Not

- Read either finding as `exposed`.
- Offer a repair-ready packet on either finding.
- Claim a runtime outcome; this is static evidence only.
