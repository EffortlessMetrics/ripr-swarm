# Fixture: typescript_set_dedupe_unseen

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21212.

## Given

`f(list)` in `src/m.ts` returns `[...new Set(list)]`; the change makes it
`list.slice()`.
The only related test asserts `expect(f([2, 1])).toEqual([2, 1])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: the tested list holds no value twice,
so the old and the changed
function return the same value for the tested list (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:222b0fe9 -> weakly_exposed
```

## Must Not

- Credit a list on which both versions agree.
- Infer a runtime mutation result from static evidence.
