# Fixture: typescript_near_twin_rounding_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23393.

## Given

`price` in `src/fee.ts` formats with `toPrecision(3)` instead of `toFixed(2)`.
The test formats 12.5, which `toFixed` writes as `12.50` and `toPrecision` as `12.5`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the test fails without the change.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_fee.ts:typescript_preview:bf388985 -> exposed
```

## Must Not

- Withhold credit from a check that tells the two versions apart.
- Infer a runtime mutation result from static evidence.
