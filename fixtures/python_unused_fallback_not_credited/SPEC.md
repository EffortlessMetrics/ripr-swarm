# Fixture: python_unused_fallback_not_credited

Spec: RIPR-SPEC-0028

## Given

`take_limit` returns `options.pop("limit", 10)`, and the edit changes the fallback to `20`. The only test asserts `take_limit({"limit": 5}) == 5`. The dict holds the key, so Python ignores the fallback and the test passes on the old and the new code.

## When

`cargo xtask fixtures python_unused_fallback_not_credited`

## Then

The finding reads `weakly_exposed` and asks for `options` without the key `"limit"` (#17965).

The expected static class per finding (machine-checked against
`expected/check.json` by `check-fixture-contracts`, #12928):

```expected-classes
probe:src_lib.py:python_preview:9badccc9 -> weakly_exposed
```

## Must Not

Credit a fallback edit as `exposed` when every observed dict holds the key.
