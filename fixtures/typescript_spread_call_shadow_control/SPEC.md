# Fixture: typescript_spread_call_shadow_control

Spec: RIPR-SPEC-0243

Additional contract: #18991.

## Given

`items(2)` returns `[6]` where it returned `[4]`. The only test asserts
`[...items(2)]` through the import, with nothing declared over it. It is the
control for `typescript_spread_call_shadow`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed` through the exact-value matcher, so refusing the
shadowed spread does not refuse a plain one.

The expected class per finding (read independently of the golden,
`check-fixture-contracts`):

```expected-classes
probe:src_items.ts:typescript_preview:f4579827 -> exposed
```

## Must Not

- Drop the relation because the call follows a spread.
- Infer a runtime mutation result from static evidence.
