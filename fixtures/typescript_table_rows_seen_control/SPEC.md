# Fixture: typescript_table_rows_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18936.

## Given

`f(s)` in `src/m.ts` returns `s.replace(/-+$/, "")`; the change makes it
`s.replace(/-$/, "")`.
The only related test asserts `expect(f(text)).toBe(text[0])` for each text of
`["a", "b--"]`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: one text of the table ends in two dashes,
so the assertion fails on the
changed version (RIPR-SPEC-0243, a change the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:b5f407eb -> exposed
```

## Must Not

- Withdraw credit when a single row shows the change.
- Infer a runtime mutation result from static evidence.
