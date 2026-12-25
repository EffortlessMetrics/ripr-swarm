# Fixture: typescript_set_dedupe_seen_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21212.

## Given

`f(list)` in `src/m.ts` returns `[...new Set(list)]`; the change makes it
`list.slice()`.
The only related test asserts `expect(f([2, 1, 2])).toEqual([2, 1])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the tested list holds 2 twice,
so the assertion fails on the
changed version (RIPR-SPEC-0243, a change the tested inputs cannot show).

The honesty corpus independently requires that credit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:222b0fe9 -> exposed
```

## Must Not

- Withdraw credit from a list on which the versions differ.
- Infer a runtime mutation result from static evidence.
