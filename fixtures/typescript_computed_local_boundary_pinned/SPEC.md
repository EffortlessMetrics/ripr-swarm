# Fixture: typescript_computed_local_boundary_pinned

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21049.

## Given

`f(value)` in `src/m.ts` keeps `value.trim()` in a local and returns `"short"`
when `text.length <= 3`; the change makes it `text.length < 3`.
The only related test asserts `expect(f(" abc ")).toBe("short")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the trimmed input has length 3, so the old function
returns `"short"` and the new one `"abc"`, and the test states `"short"`.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:4b1c546b -> exposed
```

## Must Not

- Require the compared value to be an argument of the call.
- Infer a runtime mutation result from static evidence.
