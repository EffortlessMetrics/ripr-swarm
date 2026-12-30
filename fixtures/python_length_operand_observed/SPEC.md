# Fixture: python_length_operand_observed

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test checks that `f([], True)` returns `'no'`. A second test checks
the ordinary call `f([1])` returns `'ok'`.

## When

The guard changes from `len(xs) > 2` to `len(xs) > 2 or strict`.

## Then

The empty list makes the comparison false. The flag changes the return
from `'ok'` to `'no'`, so only the new version passes both tests (#22359).

```expected-classes
probe:pick.py:python_preview:a9d08d05 -> exposed
```

## Must Not

Require an input at length two for an edit to the flag.
