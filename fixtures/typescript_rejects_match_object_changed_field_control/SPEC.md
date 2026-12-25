# Fixture: typescript_rejects_match_object_changed_field_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20319.

## Given

`load(id)` in `src/m.ts` throws `new HttpError("bad id " + id, 400)`; the change
makes the message `"wrong id " + id`. `HttpError` sets `code = "E_BAD"` on every
instance.
The only related test asserts
`await expect(load(-1)).rejects.toMatchObject({ message: "bad id -1" })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the matched object lists `message`, the field the
change moves. Positive control for
`typescript_rejects_match_object_other_field`.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:4a568bb6 -> exposed
```

## Must Not

- Withdraw credit from a `toMatchObject` that lists the changed field.
- Infer a runtime mutation result from static evidence.
