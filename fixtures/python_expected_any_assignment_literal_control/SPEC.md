# Fixture: python_expected_any_assignment_literal_control

Spec: RIPR-SPEC-0238

## Given

`cfg` changes `"size": n * 3` to `"size": n * 4` in its returned dict. The
test file binds `anything = 6` at module level and asserts
`cfg(2) == {"size": anything, "unit": "px"}`.

## When

`cargo xtask fixtures python_expected_any_assignment_literal_control`

## Then

The finding is `exposed`: the assignment alias binds a literal, so the
expected side pins the size value and the equality is an exact check
(rule 1, #17967 control).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:211c0d51 -> exposed
```

## Must Not

Weaken the finding to `weakly_exposed` merely because the expected side is
spelled through an assignment alias; only a wildcard-only right-hand side
binds the wildcard.
