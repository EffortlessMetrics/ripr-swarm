# Fixture: python_spread_raise_reached

Spec: RIPR-SPEC-0238

## Given

Issue #21288. The change rewords the message of the first `raise` of
`find_root`, which is written over several lines. The test passes no roots
and pins the new message, so it fails on the old version.

## When

`cargo xtask fixtures python_spread_raise_reached`

## Then

The finding is `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_loader.py:python_preview:v1-ab5c7496 -> exposed
```

## Must Not

- Read `weakly_exposed` because another `raise` of the function has another
  message.
