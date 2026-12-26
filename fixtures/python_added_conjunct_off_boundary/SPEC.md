# Fixture: python_added_conjunct_off_boundary

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test asserts `label(5) == "5B"` for `label(n, unit="B")`.

## When

The diff changes `if n == 1:` to `if n == 1 and unit != "K":`.

## Then

The input 5 makes the first comparison false in both versions, so adding another conjunct leaves the returned value unchanged. The predicate finding for `label` reads `weakly_exposed` (#18203).

```expected-classes
probe:src_fx_core.py:python_preview:1cf8280d -> weakly_exposed
```

## Must Not

Credit a test whose return-value assertion passes on both versions.
