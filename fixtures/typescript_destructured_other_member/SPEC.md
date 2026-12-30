# Fixture: typescript_destructured_other_member

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22791.

## Given

`run` in `src/run.ts` changes from `x + 2` to `x + 3`.
The only test takes `run` out of `other`, an object of the same module with another function under that name.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the test never runs the changed function (RIPR-SPEC-0243, direct
relations).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

## Must Not

- Credit a call of another function that has the same name.
- Infer a runtime mutation result from static evidence.
