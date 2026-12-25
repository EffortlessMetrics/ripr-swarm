# Fixture: python_skipif_direct_sibling_keeps_limit

Spec: RIPR-SPEC-0238

## Given

The same change as `python_skipif_sibling_without_oracle`. The active test still reaches `compile_path` only through `make_route`, but the `skipif` test now calls `compile_path` directly and asserts its exact result.

## When

`cargo xtask fixtures python_skipif_direct_sibling_keeps_limit`

## Then

The finding stays `static_unknown` with `test_activation_unresolved`. Whether the skipped test runs decides whether an exact assertion observes the change, and its condition is not evaluated (#17646 control).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1fe25b3e -> static_unknown
```

## Must Not

- Read `weakly_exposed` as a gap the skipped test may already catch.
- Read `exposed` through a test that may not run.
