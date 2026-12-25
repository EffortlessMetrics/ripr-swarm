# Fixture: typescript_imported_constant_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18936.

## Given

`f(s)` in `src/m.ts` returns `s.startsWith(PREFIX)`, with `PREFIX` imported
from `src/names.ts`; the change makes it `s.includes(PREFIX)`.
The only related test asserts `expect(f("id-x-")).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the tested text holds the prefix at its end,
so the assertion fails on the
changed version (RIPR-SPEC-0243, a change the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:4015c23b -> exposed
```

## Must Not

- Withdraw credit from a text on which the versions differ.
- Infer a runtime mutation result from static evidence.
