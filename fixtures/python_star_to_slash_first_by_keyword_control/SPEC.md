# Fixture: python_star_to_slash_first_by_keyword_control

Spec: RIPR-SPEC-0028

## Given

The same edit with a test that passes `fp` by keyword. It passes before the
edit and stops with a `TypeError` after it.

## When

`cargo xtask fixtures python_star_to_slash_first_by_keyword_control`

## Then

The finding reads `exposed`: only the old header accepts the call (#20977).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:28b59c60 -> exposed
```

## Must Not

The rule for changed markers must not withhold credit from a call that one
header refuses.
