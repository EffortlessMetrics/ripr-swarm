# Fixture: python_equal_answers_one_call_apart

Spec: RIPR-SPEC-0238

## Given

The edit of `python_equal_answers_all_calls`, with a second test that calls the
function with `-3`. The old line returns `0` there and the new one `1`.

## When

`cargo xtask fixtures python_equal_answers_one_call_apart`

## Then

The finding is `exposed`: the second test passes on one version only.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:41b8cd0b -> exposed
```

## Must Not

Do not withhold credit because another call returns one value from both
versions.
