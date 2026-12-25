# Fixture: typescript_seen_separator_change_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18936.

## Given

`f(input)` in `src/m.ts` joins the parts after the first `?` with `"?"`; the
change joins them with `""`.
The only related test asserts `expect(f("/a?b=1?c")).toBe("/a?b=1?c")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_unseen_separator_change`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:a44a4baa -> exposed
```

## Must Not

- Withdraw credit from an input that uses the changed separator.
- Infer a runtime mutation result from static evidence.
