# Fixture: typescript_near_twin_rounding_blind

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23393.

## Given

`price` in `src/fee.ts` formats with `toPrecision(3)` instead of `toFixed(2)`.
The only test formats 1.5, which both write as `1.50`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both versions return `1.50` for the tested number.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before and after the change.

```expected-classes
probe:src_fee.ts:typescript_preview:bf388985 -> weakly_exposed
```

## Must Not

- Give credit for a test that passes on both versions.
- Infer a runtime mutation result from static evidence.
