# Fixture: typescript_number_parse_plain_text

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22650.

## Given

`weight(text)` in `src/m.ts` changes from `Number(text)` to `parseFloat(text)`.
The only related test asserts `expect(weight("12")).toBe(12)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both versions read `"12"` as 12, and a text such
as `"12px"` tells them apart (RIPR-SPEC-0243, a change the tested inputs cannot
show).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before and after the change.

```expected-classes
probe:src_m.ts:typescript_preview:58a000ea -> weakly_exposed
```

## Must Not

- Report `exposed` for a text both versions read alike.
- Infer a runtime mutation result from static evidence.
