# Fixture: python_module_owner_stand_in_indirect_control

Spec: RIPR-SPEC-0028

## Given

The same change and the same three tests as `python_module_owner_stand_in_indirect`, without the module-level redefinitions: the tests call the imported owners.

## When

`cargo xtask fixtures python_module_owner_stand_in_indirect_control`

## Then

All three findings are `exposed`.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_shop.py:python_preview:3e5b25e0 -> exposed
probe:src_shop.py:python_preview:1b340981 -> exposed
probe:src_shop.py:python_preview:v1-9765f055 -> exposed
```

## Must Not

Withhold credit from a test that calls the imported owner through a bound local, a `pytest.raises` block or captured output.
