# Fixture: typescript_deleted_guard_not_entered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20873.

## Given

The change deletes the guard `if (a < 0) { return 0; }` from `f(a)` in `src/m.ts`.
The only related test asserts `expect(f(4)).toBe(4)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

Both base-side findings stay below `exposed`. The one on `return 0;` reads `reachable_unrevealed`:
`f(4)` never ran that line in the base version.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:423d29f9 -> weakly_exposed
probe:src_m.ts:typescript_preview:febeb234 -> reachable_unrevealed
```

## Must Not

- Credit an assertion for a deleted line that no tested input ran.
- Infer a runtime mutation result from static evidence.
