# Fixture: python_imported_builtin_alias_raise_match

Spec: RIPR-SPEC-0238
Spec: RIPR-SPEC-0108

## Given

`parse_release` in `src/verlib/version.py` raises an error for a version with
a non-digit part. `src/verlib/errors.py` binds `InvalidVersion = ValueError`,
an alias of the builtin, not a class of its own. The test runs
`parse_release("1.x")` under
`pytest.raises(InvalidVersion, match="invalid version")`, importing
`InvalidVersion` from `verlib.errors` as the owner does.

## When

The sole diff changes line 7 of `src/verlib/version.py` from
`raise ValueError("invalid version")` to
`raise InvalidVersion("invalid version")`.

## Then

Exactly one finding is reported for line 7, owned by
`python:src/verlib/version.py::parse_release`, classified `weakly_exposed`:
the context names the new class exactly, but its defining module does not
bind it by a class statement, so static evidence cannot tell it from the old
`ValueError` (#15356 residual). It is the old class: pytest passes the test
against both raises.

```expected-classes
probe:src_verlib_version.py:python_preview:v1-95a569c4 -> weakly_exposed
```

## Must Not

Promote this finding to `exposed` because the expected class is spelled like
the new raise, or erase it to read clean.
