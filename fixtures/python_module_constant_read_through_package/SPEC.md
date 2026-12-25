# Fixture: python_module_constant_read_through_package

Spec: RIPR-SPEC-0028

## Given

`isoformat.py` computes `STAMP` at import from two other constants, and the
package's `__init__.py` re-exports it. The edit changes that statement. A
test in a file of another name imports `STAMP` from the package and uses it.

## When

`cargo xtask fixtures python_module_constant_read_through_package`

## Then

The finding reads `static_unknown` with `missing_import_graph`, and the
limit names the test and `STAMP`: the test imports the module and reads a
value it computes, and the analyzer does not follow the value (#20580).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:clock_isoformat.py:python_preview:980afa9c -> static_unknown
```

## Must Not

- Read `no_static_path`, which says that no test runs the statement.
- Credit the test's assertion.
