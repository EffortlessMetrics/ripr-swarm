# Fixture: python_patched_argv_owner_reads_it

Spec: RIPR-SPEC-0238

## Given

The same autouse fixture as `python_patched_argv_fixture_control`. The edit
changes `main`, which reads `sys.argv` when it gets no argument.

## When

`cargo xtask fixtures python_patched_argv_owner_reads_it`

## Then

The finding keeps `static_unknown` with `mocked_module`, and the limit names
the fixture and its file: the analyzer does not follow the patched value
into the owner (#20583).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_calc.py:python_preview:d1b84bd1 -> static_unknown
```

## Must Not

- Credit an owner that reads the value a fixture patched.
