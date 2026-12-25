# Fixture: typescript_imported_constant_unseen

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #18936.

## Given

`f(s)` in `src/m.ts` returns `s.startsWith(PREFIX)`, with `PREFIX` imported
from `src/names.ts`; the change makes it `s.includes(PREFIX)`.
The only related test asserts `expect(f("x-id")).toBe(true)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the tested text starts with the prefix,
so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:4015c23b -> weakly_exposed
```

## Must Not

- Credit a text that both versions accept.
- Infer a runtime mutation result from static evidence.
