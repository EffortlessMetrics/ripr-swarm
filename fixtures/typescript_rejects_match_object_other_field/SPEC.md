# Fixture: typescript_rejects_match_object_other_field

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20319.

## Given

`load(id)` in `src/m.ts` throws `new HttpError("bad id " + id, 400)`; the change
makes the message `"wrong id " + id`. `HttpError` sets `code = "E_BAD"` on every
instance.
The only related test asserts
`await expect(load(-1)).rejects.toMatchObject({ code: "E_BAD" })`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the matched object lists only `code`, which
neither version of the thrown error changes (RIPR-SPEC-0243, a rejected error
matched on another field).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:4a568bb6 -> weakly_exposed
```

## Must Not

- Credit a `toMatchObject` whose listed fields the change cannot move.
- Infer a runtime mutation result from static evidence.
