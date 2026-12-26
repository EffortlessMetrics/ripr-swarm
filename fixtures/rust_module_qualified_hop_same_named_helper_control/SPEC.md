# Fixture: rust_module_qualified_hop_same_named_helper_control

Spec: RIPR-SPEC-0159

## Given

`is_big` in `src/lib.rs` calls `eval::big(v)`, and an inline `mod tests` with
`use super::*;` pins `is_big` at 10 and 9. The changed line is in another
function of the same name, `other::big` in `src/other.rs`, which nothing calls.

## When

```bash
cargo xtask fixtures rust_module_qualified_hop_same_named_helper_control
```

## Then

The tests run `eval::big`, never `other::big`, so the changed function gains no
credit from them. The positive twin is
`rust_module_qualified_hop_test_module_glob`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_other.rs:predicate:75cb72b6 -> weakly_exposed
probe:src_other.rs:return_value:ecf27aae -> weakly_exposed
```

## Must Not

- Read `exposed` because a test reaches another module's function of the same
  name.
