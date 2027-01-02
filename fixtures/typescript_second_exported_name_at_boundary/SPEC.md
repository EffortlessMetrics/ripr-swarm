# Fixture: typescript_second_exported_name_at_boundary

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21415.

## Given

`src/fits.ts` exports `fits(size, limit)` and gives it a second name with
`export const allowed = fits`. The change turns `size < limit` into
`size <= limit`. One test asserts `fits(3, 5)`, the other
asserts `allowed(5, 5)`, at the boundary.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: a call of `allowed` runs `fits`, and the tested input
tells the two comparisons apart.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_fits.ts:typescript_preview:af3eecde -> exposed
```

## Must Not

- Report a gap for a boundary the second name is tested at.
- Infer a runtime mutation result from static evidence.
