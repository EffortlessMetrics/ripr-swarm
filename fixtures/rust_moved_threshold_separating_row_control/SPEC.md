# Fixture: rust_moved_threshold_separating_row_control (control: a moved threshold tested at an input the two lines treat differently)

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #19067

## Given

The same owner and diff as `rust_moved_threshold_new_bound_row`: `score >= 70`
becomes `score >= 71`. The related test calls the owner at the old threshold:

```rust
assert_eq!(grade(70), "pass");
```

`70 >= 70` is true and `70 >= 71` is false, so the test passes on the old
source and fails on the new one.

## When

`ripr check` analyzes the diff.

## Then

The one predicate finding reads `exposed`: a related test input separates the
old and the new comparison, although it does not equal the new threshold.

```expected-classes
probe:src_lib.rs:predicate:3c7821a4 -> exposed
```

## Must Not

- Ask for a row at the new threshold (`score == 71`) when a separating row
  exists.
- Claim a runtime outcome; this is static evidence only.
