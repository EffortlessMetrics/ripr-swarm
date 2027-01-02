# Fixture: typescript_second_exported_name_off_boundary

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21415.

## Given

`src/fits.ts` exports `fits(size, limit)` and gives it a second name with
`export const allowed = fits`. The change turns `size < limit` into
`size <= limit`. One test asserts `fits(3, 5)`, the other
asserts `allowed(4, 5)`, below the boundary.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both tests relate, and neither passes a size
that equals the limit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_fits.ts:typescript_preview:af3eecde -> weakly_exposed
```

## Must Not

- Credit a second name whose tested input no version tells apart.
- Infer a runtime mutation result from static evidence.
