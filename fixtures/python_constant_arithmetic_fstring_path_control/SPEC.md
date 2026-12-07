# Fixture: python_constant_arithmetic_fstring_path_control

Spec: RIPR-SPEC-0028

## Given

The same divisor change as `python_constant_arithmetic_no_exposed_credit`:
`months` changes `return round(days / 30.5)` to `return round(days / 30.4)`.
The test asserts `months(31) == 1` directly and `f"{months(137)}" == "5"`.

## When

`cargo xtask fixtures python_constant_arithmetic_fstring_path_control`

## Then

The finding stays `exposed`: the f-string's replacement field calls
`months(137)`, where `/30.5` gives `4` and `/30.4` gives `5`, so the suite
fails on the old code. The lexer yields the f-string as one string token and
the row reader skips calls inside quotes, so the #16973 gate does not demote a
finding whose related test holds an f-string with a replacement field (#17164
review).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:d77f5c93 -> exposed
```

## Must Not

Read the finding `weakly_exposed` or name `137` as a missing input while an
f-string in the test passes it.
