# Fixture: python_guarded_rebind_distinguishing_input

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test asserts `label(0) == "0B"` for `label(n, unit="B")`.

## When

The diff changes `if n == 1:` to `if n <= 1:`.

## Then

The default unit leaves the assignment to `n` unexecuted. The input 0 takes the fallback before the edit and the first return afterward. The predicate finding for `label` reads `exposed` (#18203).

```expected-classes
probe:src_fx_core.py:python_preview:c6a7e366 -> exposed
```

## Must Not

Downgrade the test that distinguishes the old and new predicates.
