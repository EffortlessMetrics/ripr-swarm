# Fixture: python_environment_membership_member_no_credit

Spec: RIPR-SPEC-0238

Additional contract: #17643 (#15632 residual); RIPR-SPEC-0108 (honesty corpus).

## Given

`disabled()` reads `value = os.environ.get("PKG_DISABLED", "")` and returns
`value.casefold() in {"1", "true", "y"}` (the python-dotenv shape). The diff
removes `"y"`. The tests set the variable with `mock.patch.dict(os.environ,
...)` and `monkeypatch.setenv(...)` to `"1"` and `"true"` only and assert
`disabled() is True`. The real tests pass on the edit.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed` with the missing discriminator
`value.casefold() == "y"`: the membership subject is read from the
environment, whose test settings are not read as inputs, so no test input is
placed on the removed member.

```expected-classes
probe:pkg_core.py:python_preview:4dda3472 -> weakly_exposed
```

## Must Not

- Read `exposed` for a membership edit no test input reaches.
- Infer a runtime mutation result from static evidence.
