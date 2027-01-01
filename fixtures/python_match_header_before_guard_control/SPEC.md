# Fixture: python_match_header_before_guard_control

Spec: RIPR-SPEC-0260

## Given

`clamp` reads `match top:`, then returns `0` under `if num > top:`. The last line changes from `return top` to `return top + 1`. A second test asserts `clamp(3, 4) == 5`. That call reaches the changed line, and the test fails on the old code.

## When

`cargo xtask fixtures python_match_header_before_guard_control`

## Then

The finding reads `exposed` (#22125).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:1a058b64 -> exposed
```

## Must Not

Withhold the credit when a test passes an input that gets past the earlier `if`.
