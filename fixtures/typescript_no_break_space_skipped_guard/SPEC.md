# Fixture: typescript_no_break_space_skipped_guard

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22792.

## Given

`src/size.ts` has no-break spaces (U+00A0) between its tokens. The changed line
is the return inside `if (Array.isArray(x))` (`1` to `99`). The only test calls
`size(5)`, which never enters that branch.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`, as with ordinary spaces (RIPR-SPEC-0243, source text).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and passes after it.

## Must Not

- Credit a test that never enters the changed branch, however the code is spaced.
- Infer a runtime mutation result from static evidence.
