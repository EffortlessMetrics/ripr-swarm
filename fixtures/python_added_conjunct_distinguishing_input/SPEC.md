# Fixture: python_added_conjunct_distinguishing_input

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test asserts `label(1, "K") == "one"` for `label(n, unit="B")`.

## When

The diff changes `if n == 1:` to `if n == 1 and unit != "K":`.

## Then

The input 1 satisfies the first comparison, while the unit K makes the added conjunct false. The test catches the change from `"one"` to `"1K"`. The predicate finding for `label` reads `exposed` (#18203).

```expected-classes
probe:src_fx_core.py:python_preview:1cf8280d -> exposed
```

## Must Not

Downgrade the test that distinguishes the old and new predicates.
