# Fixture: rust_module_qualified_hop_reshaped_result_not_credited

Spec: RIPR-SPEC-0159

## Given

The control for `rust_module_qualified_hop_forwards_result`: the public
wrapper's tail is `eval::big(v) || v > 5`, which reshapes the helper's result.
The integration test asserts `true` at inputs 10 and 9, so a boundary mutant
of `big` passes the test.

## When

```bash
cargo xtask fixtures rust_module_qualified_hop_reshaped_result_not_credited
```

## Then

The qualified hop still carries reach, but the tail is not exactly the
qualified call, so no result is forwarded and the finding stays below
`exposed` with `helper_result_not_forwarded` (#5330 refusal control).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_eval.rs:predicate:82101baf -> propagation_unknown
probe:src_eval.rs:return_value:f288d932 -> propagation_unknown
```

## Must Not

- Credit the reshaped tail as forwarding because it begins with the qualified call.
