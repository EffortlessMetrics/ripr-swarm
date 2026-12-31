# Fixture: typescript_near_twin_order_blind

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23393.

## Given

`tags` in `src/tags.ts` puts the common tag before the own one.
The only test compares the whole `Set` with `toEqual`, which does not look at the order.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both versions return the same members, and the equality does not see their order.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before and after the change.

```expected-classes
probe:src_tags.ts:typescript_preview:775b9d77 -> weakly_exposed
```

## Must Not

- Give credit for a test that passes on both versions.
- Infer a runtime mutation result from static evidence.
