# Fixture: typescript_near_twin_order_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23393.

## Given

`tags` in `src/tags.ts` puts the common tag before the own one.
The test spreads the `Set` and compares the list, which shows the order.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the test fails without the change.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_tags.ts:typescript_preview:775b9d77 -> exposed
```

## Must Not

- Withhold credit from a check that tells the two versions apart.
- Infer a runtime mutation result from static evidence.
