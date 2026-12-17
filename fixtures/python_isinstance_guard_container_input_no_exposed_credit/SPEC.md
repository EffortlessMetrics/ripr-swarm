# Fixture: python_isinstance_guard_container_input_no_exposed_credit

Spec: RIPR-SPEC-0260

## Given

`to_bool` lower-cases its argument only inside `if isinstance(val, str):`.
The diff changes that line from `val.lower()` to `val.casefold()` (the
python-attrs `to_bool` shape from #17393). The only strong related test,
`test_unhashable`, asserts `pytest.raises(ValueError, match=...)` around
`to_bool([])`. A list never satisfies `isinstance(val, str)`, so the changed
line never runs under that input. The other test, `assert to_bool("on")`, is
a smoke check. The module also contains the text `bool:` inside an f-string
message, which is not a rebinding of the builtin `bool`.

## When

`cargo xtask fixtures python_isinstance_guard_container_input_no_exposed_credit`

## Then

The finding is `weakly_exposed` and names `isinstance(val, str)` as the guard
no observed strong input satisfies.

```expected-classes
probe:src_convert.py:python_preview:2243d62b -> weakly_exposed
```

## Must Not

Promote the finding to `exposed` from the exact error assertion whose input
never enters the guarded arm. The RIPR-SPEC-0108 honesty corpus independently
forbids promotion.
