# Fixture: typescript_omitted_default_branches_differ_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20429.

## Given

`slugify(s, opts)` in `src/m.ts` lowercases `s` when `opts.lower ?? true` holds;
the change makes that default `false`.
The only related test asserts `expect(slugify("Abc")).toBe("abc")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the tested input gives another value after the
change. Positive control for
`typescript_omitted_default_branches_agree`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:372a39df -> exposed
```

## Must Not

- Withdraw credit from an input on which the default matters.
- Infer a runtime mutation result from static evidence.
