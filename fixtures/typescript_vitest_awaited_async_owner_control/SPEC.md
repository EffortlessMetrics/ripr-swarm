# Fixture: typescript_vitest_awaited_async_owner_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0243 rule 9c (#21887).

## Given

An `async` owner returns `"big"` above a limit and `"ok"` otherwise. The change
turns `n > 50` into `n >= 50`. The only test calls the owner at `50` and
awaits the call and compares its value with `"ok"`.

## When

Analyze the change in `diff.patch` with the TypeScript adapter.

## Then

The predicate finding is `exposed`.

## Must Not

- Withdraw credit from an awaited call because the owner is `async`.
- Infer a runtime mutation result from static evidence.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_load.ts:typescript_preview:313dfff9 -> exposed
```
