# Fixture: python_match_header_before_guard_weakly_exposed

Spec: RIPR-SPEC-0260

## Given

`clamp` reads `match top:`, then returns `0` under `if num > top:`. The last line changes from `return top` to `return top + 1`. The only test asserts `clamp(8, 4) == 0`. That call leaves at `if num > top`, so the test passes on the old and the new code.

## When

`cargo xtask fixtures python_match_header_before_guard_weakly_exposed`

## Then

The finding reads `weakly_exposed`: the colon that ends `match top:` is no annotation of `top`, so the earlier exit is read (#22125).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1a058b64 -> weakly_exposed
```

## Must Not

Credit a line as `exposed` when every observed call leaves at an earlier `if`, because a `match` header names a parameter of that `if`.
