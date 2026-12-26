# Fixture: rust_moved_threshold_strong_oracle_at_new_bound (false-exposed guard: the exact assertion sits on the call the move does not affect)

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19139

## Given

The diff moves `score >= 70` to `score >= 71`. One test calls the owner twice:

```rust
assert!(!grade(70).is_empty());
assert_eq!(grade(71), "pass");
```

`score == 70` is the only input the old and the new line treat differently,
and its assertion does not tell `"pass"` from `"fail"`. `grade(71)` is
`"pass"` on both lines. The test passes on the old and on the new source.

## When

`ripr check` analyzes the diff.

## Then

The one predicate finding reads `weakly_exposed`. Same-test pairing reads the
boundary call from the same stand-in comparison activation reads (the
separating input, #19067), so the exact assertion on `grade(71)` is not
paired with the boundary input `grade(70)`.

```expected-classes
probe:src_lib.rs:predicate:3c7821a4 -> weakly_exposed
```

## Must Not

- Pair the separating input of one call with an exact assertion on a call at
  the new threshold.
- Lose `exposed` when the exact assertion is on the separating call
  (`rust_moved_threshold_separating_row_control`).
- Claim a runtime outcome; this is static evidence only.
