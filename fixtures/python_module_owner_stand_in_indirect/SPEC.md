# Fixture: python_module_owner_stand_in_indirect

Spec: RIPR-SPEC-0028

## Given

`fee`, `check` and `say` each change one line. The test module imports all three and then defines functions of the same names at module level, so every test calls a substitute and passes on the old and the new code. The tests read the call through a bound local, a `pytest.raises` block and captured output (#21626).

## When

`cargo xtask fixtures python_module_owner_stand_in_indirect`

## Then

All three findings are `weakly_exposed`: no assertion observes the imported owners.

Why the cards: each finding keeps a strong oracle that does not observe the owner, so each carries one `Orthogonal` repair card.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:3e5b25e0 -> weakly_exposed
probe:src_shop.py:python_preview:1b340981 -> weakly_exposed
probe:src_shop.py:python_preview:v1-9765f055 -> weakly_exposed
```

## Must Not

Report `exposed` from a test whose calls run a module-level substitute of the imported owner.
