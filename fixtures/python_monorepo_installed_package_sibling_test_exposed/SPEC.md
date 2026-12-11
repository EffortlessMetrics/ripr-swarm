# Fixture: python_monorepo_installed_package_sibling_test_exposed

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17534

## Given

`libs/a` and `libs/b` are two projects of one repository, each with a
`setup.cfg`. `libs/a/liba/mathx.py` changes `f` from `x > 18` to `x >= 18`.
The only test lives in the other project, `libs/b/tests/test_gate.py`,
imports the function by its installed name (`from liba.mathx import f`) and
asserts `f(18) is True` and `f(17) is False`.

With `libs/a` on the import path the test fails on the old tree and passes
on the new tree (`pytest`), so it does tell the two apart.

## When

```bash
cargo xtask fixtures python_monorepo_installed_package_sibling_test_exposed
```

## Then

The `predicate` finding reads `exposed`, with `test_f` as a related test
carrying an `exact_value`/`strong` assertion.

`python_monorepo_same_named_module_other_project_not_related` is the other half of the pair.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:libs_a_liba_mathx.py:python_preview:15f124e7 -> exposed
```

## Must Not

- Drop the sibling project's test because the package is flat-layout
  rather than under `src/`.
- Claim from static evidence that the test catches the change.
