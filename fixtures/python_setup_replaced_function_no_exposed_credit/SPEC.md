# Fixture: python_setup_replaced_function_no_exposed_credit

Spec: RIPR-SPEC-0238

Additional contract: #22236 (a function or a stored field replaced before the test); RIPR-SPEC-0108 (honesty corpus).

## Given

`price` returns `value + 2`, and `Basket.add` stores `value + 2` in a field. The
edit changes both added amounts. The test class replaces both in `setUpClass`
through local names (`target = prices`, `target.price = lambda value: 5`;
`basket = Basket`, `basket.add = put`). The tests then assert
`prices.price(3) == 5` and, after `basket.add(3)`, `basket.total == 5`. The
owners never run, so the real tests pass before and after the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

Both findings stay `weakly_exposed`: the module a local name is bound to is the
owner's module, and the stored-field credit asks whether the method was replaced.

```expected-classes
probe:app_prices.py:python_preview:46fa86b0 -> weakly_exposed
probe:app_prices.py:python_preview:5cca9de5 -> weakly_exposed
```

## Must Not

- Credit an assertion on a function the setup of the test replaced on its module.
- Credit a field that a stand-in for the method stored.
- Infer a runtime mutation result from static evidence.
