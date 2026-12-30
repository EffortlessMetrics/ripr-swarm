# Fixture: typescript_number_parse_unit_text_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22650.

## Given

`weight(text)` in `src/m.ts` changes from `Number(text)` to `parseFloat(text)`.
The only related test asserts `expect(weight("12kg")).toBe(12)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: `Number("12kg")` is `NaN` and `parseFloat("12kg")` is 12.
Positive control for `typescript_number_parse_plain_text`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:58a000ea -> exposed
```

## Must Not

- Withdraw credit from a text that tells the versions apart.
- Infer a runtime mutation result from static evidence.
