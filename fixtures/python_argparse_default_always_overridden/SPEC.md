# Fixture: python_argparse_default_always_overridden

Spec: RIPR-SPEC-0028
Spec: RIPR-SPEC-0108

## Given

The default of `--maxkb` changes from `500` to `5000`. Both tests pass the
option, so they pass on both versions:

```python
assert main(["--maxkb", "9", "10"]) == 1
```

## When

The exact diff is analyzed.

## Then

The finding reads `weakly_exposed` and asks for an argument list without
`--maxkb`.

## Must Not

Read an assertion as noticing a default that every run in the tests overrides.

Refs #20394.
