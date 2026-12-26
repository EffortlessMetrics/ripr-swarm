# Fixture: rust_same_file_super_path_entry

Spec: RIPR-SPEC-0159

## Given

The public wrapper `is_big` in `src/lib.rs`, whose whole body is the
module-qualified call `eval::big(v)`, and an inline `mod tests` below it with
no import: its tests call `super::is_big(..)`. The changed line is the private
helper `big` in `src/eval.rs`, and the tests pin inputs 10 and 9 with exact
assertions on the wrapper's return.

## When

```bash
cargo xtask fixtures rust_same_file_super_path_entry
```

## Then

The `super::` path names the wrapper of the test's own file, so the tests
relate to the helper through it.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_eval.rs:predicate:82101baf -> exposed
probe:src_eval.rs:return_value:f288d932 -> exposed
```

## Must Not

- Read `no_static_path` because the test spells the wrapper through `super::`
  instead of importing it.
