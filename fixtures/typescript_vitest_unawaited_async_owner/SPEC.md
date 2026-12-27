# Fixture: typescript_vitest_unawaited_async_owner

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0243 rule 9c (#21887).

## Given

An `async` owner returns `"big"` above a limit and `"ok"` otherwise. The change
turns `n > 50` into `n >= 50`. The only test calls the owner at `50` and
compares the un-awaited result with `"ok"`.

## When

Analyze the change in `diff.patch` with the TypeScript adapter.

## Then

The predicate finding is `weakly_exposed`.

## Must Not

- Read a comparison with the promise itself as an exact-value check.
- Suggest an assertion on the call that does not await it.
- Infer a runtime mutation result from static evidence.

The expected class is pinned per finding (`expected/check.json`, checked by
`check-fixture-contracts`):

```expected-classes
probe:src_load.ts:typescript_preview:313dfff9 -> weakly_exposed
```
