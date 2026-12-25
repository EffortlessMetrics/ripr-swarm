# Fixture: python_overload_stub_edit

Spec: RIPR-SPEC-0028

## Given

The edit changes the type in an `@overload` stub. The definition of `total` that
follows replaces the stub, so no call runs it.

## When

`cargo xtask fixtures python_overload_stub_edit`

## Then

There is no finding (#21265).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
```

## Must Not

- Drop a finding on the definition that runs.
