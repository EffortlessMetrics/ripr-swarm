# Fixture: python_guarded_rebind_off_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test asserts `label(5) == "5B"` for `label(n, unit="B")`.

## When

The diff changes `if n == 1:` to `if n <= 1:`.

## Then

The default unit leaves the assignment to `n` unexecuted. The input 5 takes the fallback in both versions. The predicate finding for `label` reads `weakly_exposed` (#18203).

```expected-classes
probe:src_fx_core.py:python_preview:c6a7e366 -> weakly_exposed
```

## Must Not

Credit a test whose return-value assertion passes on both versions.
