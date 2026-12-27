# Fixture: typescript_omitted_default_branches_agree

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20429.

## Given

`slugify(s, opts)` in `src/m.ts` lowercases `s` when `opts.lower ?? true` holds;
the change makes that default `false`.
The only related test asserts `expect(slugify("abc")).toBe("abc")`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: `"abc"` is already lowercase, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:372a39df -> weakly_exposed
```

## Must Not

- Credit an omitted option when both of its branches return the same value.
- Infer a runtime mutation result from static evidence.
