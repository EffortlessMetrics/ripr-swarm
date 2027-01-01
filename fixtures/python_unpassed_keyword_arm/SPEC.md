# Fixture: python_unpassed_keyword_arm

Spec: RIPR-SPEC-0260

## Given

`parse_cookie` changes how `limit` cuts the pairs, under `if "limit" in options:`.
The only test passes no `limit`, and neither does any other code.

## When

`cargo xtask fixtures python_unpassed_keyword_arm`

## Then

The finding is `weakly_exposed`: the changed line runs for no call.

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_cookies.py:python_preview:e7035d4f -> weakly_exposed
```

## Must Not

Do not read `exposed` from an exact check of a call that leaves the keyword out.
