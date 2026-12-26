# Fixture: typescript_deleted_guard_entered_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20873.

## Given

The change deletes the guard `if (a < 0) { return 0; }` from `f(a)` in `src/m.ts`.
The only related test asserts `expect(f(-4)).toBe(0)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The base-side finding on `return 0;` keeps `exposed`: `f(-4)` ran that line in the base version.

Separate executed evidence, recorded when the fixture was added (vitest
3.2.4): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_m.ts:typescript_preview:423d29f9 -> weakly_exposed
probe:src_m.ts:typescript_preview:febeb234 -> exposed
```

## Must Not

- Withdraw credit for a deleted line that the tested input ran.
- Infer a runtime mutation result from static evidence.
