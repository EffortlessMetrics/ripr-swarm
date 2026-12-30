# Fixture: python_parametrize_case_skips_boundary_call

Spec: RIPR-SPEC-0238

Additional contract: #21693; RIPR-SPEC-0108 (honesty corpus).

## Given

`shipping_fee` changes `total > 100` to `total >= 100`. The only case that
passes 100 is `(False, 100, 5)`, and the test calls `shipping_fee` under
`if enabled:`. The real test passes before and after the edit, because that
case never makes the call.

## When

Analyze the committed change in `diff.patch`.

## Then

The finding is `weakly_exposed`: a case whose own values skip the call passes
no input, so `total == 100` is named as the missing check.

```expected-classes
probe:src_shipping.py:python_preview:7c358172 -> weakly_exposed
```

The finding carries one Direct repair card: `assert shipping_fee(total) ==
expected` is a strong oracle on the owner, so the card names the missing
boundary input.

## Must Not

- Count a parametrize case as a boundary input when its own values keep the
  call from running.
- Infer a runtime mutation result from static evidence.
