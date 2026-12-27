# Fixture: python_star_to_slash_ordinary_calls

Spec: RIPR-SPEC-0028

## Given

The header of `load` has `/` where it had a bare `*`. The test passes `fp` by
position and `kind` by keyword or not at all. It passes before and after the
edit.

## When

`cargo xtask fixtures python_star_to_slash_ordinary_calls`

## Then

The finding reads `weakly_exposed` and names a call with `fp` by keyword as
the missing input (#20977).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:28b59c60 -> weakly_exposed
```

## Must Not

The exact comparisons of calls that both headers accept must not make the
finding read `exposed`.
