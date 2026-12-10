# Fixture: python_starred_pytest_row_changed_return

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test uses a literal starred argument and expected string from humanize's
`test_natural_list` table (commit `4e508a33e86455ab37f5f1cdbbaf63b0fbc8a745`).
It checks `join_items(*args) == expected` in the reduced formatter.

## When

The diff changes `elif len(words) == 2:` to `elif len(words) == 3:`.

## Then

The three-element row expected `1, 2 and 3` and passed before the edit. The new two-item formatting branch returns `1 and 2`, which fails the assertion. The predicate finding reads `exposed` (#16974).

```expected-classes
probe:src_core.py:python_preview:97113509 -> exposed
```

## Must Not

Report a missing boundary input for this failing test.
