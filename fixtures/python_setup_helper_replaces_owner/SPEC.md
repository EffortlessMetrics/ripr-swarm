# Fixture: python_setup_helper_replaces_owner

Spec: RIPR-SPEC-0238

## Given

`setUp` calls `self._start_fakes()`, which patches the name `shipping` of the
test's own module. The test passes before and after the edit, because it calls
the replacement.

## When

`cargo xtask fixtures python_setup_helper_replaces_owner`

## Then

The finding is `static_unknown` with `mocked_module` (#22845).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:shipping.py:python_preview:32401d93 -> static_unknown
```

## Must Not

- Read `exposed` from a test that calls the replacement.
