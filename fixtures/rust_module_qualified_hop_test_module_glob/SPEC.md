# Fixture: rust_module_qualified_hop_test_module_glob

Spec: RIPR-SPEC-0159

## Given

The public wrapper `is_big` in `src/lib.rs`, whose whole body is the
module-qualified call `eval::big(v)`, and an inline `mod tests` below it that
starts with `use super::*;`. The changed line is the private helper `big` in
`src/eval.rs`, and the tests pin inputs 10 and 9 with exact assertions on the
wrapper's return.

## When

```bash
cargo xtask fixtures rust_module_qualified_hop_test_module_glob
```

## Then

The glob import binds names inside `mod tests` only, so it cannot change which
module `eval` names in `is_big`. The hop forwards the helper's result and both
probes read `exposed`, as they do for the same assertions in an integration
test (`rust_module_qualified_hop_forwards_result`).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_eval.rs:predicate:82101baf -> exposed
probe:src_eval.rs:return_value:f288d932 -> exposed
```

## Must Not

- Read `no_static_path` because a test module below the caller has a glob
  import.
