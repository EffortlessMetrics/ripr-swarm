# Fixture: python_other_raise_answers_match

Spec: RIPR-SPEC-0238

## Given

Issue #21288. The change rewords the message of the first `raise` of
`find_root`, which is written over several lines. The only test reaches the
second `raise`, whose message its `match=` pins, and passes on both versions.

## When

`cargo xtask fixtures python_other_raise_answers_match`

## Then

The finding is `weakly_exposed` and asks for a test that reaches the first
`raise`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_loader.py:python_preview:v1-ab5c7496 -> weakly_exposed
```

## Must Not

- Read `exposed` because both statements raise a `ValueError`.
