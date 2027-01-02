# Fixture: python_loop_condition_deciding_element_control

Spec: RIPR-SPEC-0260

## Given

`tally` walks `xs` with `for x in xs: if x >= 10:` (edited from `if x > 10:`). The test asserts `tally([15, 10]) == 2`. The element `10` is counted only by the new condition, so the test tells the two apart.

## When

`cargo xtask fixtures python_loop_condition_deciding_element_control`

## Then

The finding stays `exposed`: one observed element gets a different answer from the old and the new comparison (#23715).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:cdfd911a -> exposed
```

## Must Not

Lower a changed loop condition to `weakly_exposed` when an observed element is decided differently by the old and the new comparison.
