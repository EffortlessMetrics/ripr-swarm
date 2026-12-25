# Fixture: typescript_computed_local_boundary_away_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21049.

## Given

`f(value)` in `src/m.ts` keeps `value.trim()` in a local and returns `"short"`
when `text.length <= 3`; the change makes it `text.length < 3`.
The only related test asserts `expect(f(" ab ")).toBe("short")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `weakly_exposed`: the trimmed input has length 2 and both
versions return `"short"`. Control for
`typescript_computed_local_boundary_pinned`.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:4b1c546b -> weakly_exposed
```

## Must Not

- Credit an input that never reaches the moved boundary.
- Infer a runtime mutation result from static evidence.
