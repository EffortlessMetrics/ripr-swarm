# Fixture: python_monorepo_same_named_module_other_project_not_related

Spec: RIPR-SPEC-0108
Related spec: RIPR-SPEC-0028
Issue: #17534

## Given

`libs/a` and `libs/b` are two projects of one repository, each with a
`setup.cfg`, and each defines its own `common/util.py` with a function `f`.
`libs/a/common/util.py` changes `f` from `x + 1` to `x + 2`. The only test,
`libs/b/tests/test_util.py`, does `from common.util import f` and asserts
`f(1) == 101`, which is `libs/b`'s own `f`.

Run from `libs/b`, the test passes on both sides of the diff (`pytest`): it
never calls the changed function.

## When

```bash
cargo xtask fixtures python_monorepo_same_named_module_other_project_not_related
```

## Then

The finding reads `no_static_path` and lists no related test.

`python_monorepo_installed_package_sibling_test_exposed` is the other half of the pair.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:libs_a_common_util.py:python_preview:21935824 -> no_static_path
```

## Must Not

- Relate `libs/b`'s test to `libs/a`'s function because both modules are
  named `common.util`.
- Read `exposed` or `weakly_exposed` from a test of another project's
  same-named module.
