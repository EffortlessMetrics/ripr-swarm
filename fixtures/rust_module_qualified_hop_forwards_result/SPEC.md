# Fixture: rust_module_qualified_hop_forwards_result

Spec: RIPR-SPEC-0159

## Given

An integration test under `tests/` calls the public wrapper `is_big`, whose
whole body is the module-qualified call `eval::big(v)`. The changed line is
the private helper `big` in `src/eval.rs`, and the test pins inputs 10 and 9
with exact assertions on the wrapper's return.

## When

```bash
cargo xtask fixtures rust_module_qualified_hop_forwards_result
```

## Then

The module-qualified hop forwards the helper's result because the wrapper's
tail is exactly that qualified call, the same rule a bare `big(v)` tail
already meets (#5330). Both probes read `exposed`, like the bare spelling.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_eval.rs:predicate:82101baf -> exposed
probe:src_eval.rs:return_value:f288d932 -> exposed
```

## Must Not

- Read below `exposed` only because the call is spelled through its module.
