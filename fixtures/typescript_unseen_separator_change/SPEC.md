# Fixture: typescript_unseen_separator_change

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18936.

## Given

`f(input)` in `src/m.ts` joins the parts after the first `?` with `"?"`; the
change joins them with `""`.
The only related test asserts `expect(f("/a?b=1")).toBe("/a?b=1")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: one `?` leaves a single part to join, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:a44a4baa -> weakly_exposed
```

## Must Not

- Credit an input that never uses the changed separator.
- Infer a runtime mutation result from static evidence.
