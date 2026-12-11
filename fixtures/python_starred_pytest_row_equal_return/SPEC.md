# Fixture: python_starred_pytest_row_equal_return

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The test uses a literal starred argument and expected string from humanize's
`test_natural_list` table (commit `4e508a33e86455ab37f5f1cdbbaf63b0fbc8a745`).
It checks `join_items(*args) == expected` in the reduced formatter.

## When

The diff changes `elif len(words) == 2:` to `elif len(words) == 3:`.

## Then

The two-element row selects a different branch after the edit. Both branches return `one and two`, so its assertion passes on both versions. The predicate finding reads `weakly_exposed` (#16974).

```expected-classes
probe:src_core.py:python_preview:97113509 -> weakly_exposed
```

## Must Not

Credit the boundary change solely because a different branch runs.
