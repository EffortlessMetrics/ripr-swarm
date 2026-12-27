# Fixture: rust_moved_threshold_new_bound_row (false-exposed guard: a moved threshold tested only at the new threshold)

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19067

## Given

The diff moves the threshold of an inclusive comparison, `score >= 70` to
`score >= 71`. The only related test calls the owner at the new threshold:

```rust
assert_eq!(grade(71), "pass");
```

`71 >= 70` and `71 >= 71` are both true, so the test passes on the old and on
the new source. The two lines differ only for `score == 70`.

## When

`ripr check` analyzes the diff.

## Then

The one predicate finding reads `weakly_exposed`, and the missing check value
is `score == 70`: an input the old and the new line treat differently, not
the new threshold.

```expected-classes
probe:src_lib.rs:predicate:3c7821a4 -> weakly_exposed
```

## Must Not

- Credit `exposed` for a row at the new threshold of a moved inclusive bound.
- Name `score == 71` as the missing input.
- Change the reading of an operator-only edit (`>` to `>=`) or of a rewrite
  that agrees on every integer (`amount >= 100` to `amount > 99`).
- Claim a runtime outcome; this is static evidence only.
