# Fixture: python_equal_raise_all_calls

Spec: RIPR-SPEC-0238

## Given

`if amount < 0:` becomes `if amount <= 0:` above a `raise`, after the function
rebinds `amount`. The only test expects that error for `-10`, which both
versions raise with the same text.

## When

`cargo xtask fixtures python_equal_raise_all_calls`

## Then

The finding is `weakly_exposed`. It names the call and the error both versions
raise, and asks for an input where one version returns.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:fdd055fb -> weakly_exposed
```

## Must Not

Do not read `exposed` from a `pytest.raises` check that passes on both versions.
