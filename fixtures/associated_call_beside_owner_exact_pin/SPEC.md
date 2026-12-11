# Fixture: associated_call_beside_owner_exact_pin

Spec: RIPR-SPEC-0197

Owner: analysis-fixtures

Issue: #17892

## Given

`Size::kb` changes its returned tail from `n * 1000` to `n * 1024`. The test
sits in the usual `mod tests { use super::*; }` module of the same file and
asserts `assert_eq!(Size::kb(2), 2048)`, which fails for the old version.

## When

`cargo xtask fixtures associated_call_beside_owner_exact_pin` runs the public diff analyzer.

## Then

The `return_value` finding is `exposed`. The file declares one `Size`, the
test's module is a direct child of the declaring module and takes the name
through the parent glob, so `Size::kb(..)` names the owner and the equality
pins its whole return value.

```expected-classes
probe:src_lib.rs:return_value:ed895af7 -> exposed
```

## Must Not

- Leave an exact assertion on the owner call at `weakly_exposed` because the
  test is not a top-level `tests/*.rs` file.
- Use mutation-runtime outcome vocabulary.
