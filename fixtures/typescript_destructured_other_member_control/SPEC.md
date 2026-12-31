# Fixture: typescript_destructured_other_member_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22791.

## Given

`run` in `src/run.ts` changes from `x + 2` to `x + 3`.
The only test takes `run` out of `api`, an object of the same module that holds `run` itself.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the test runs the changed function (RIPR-SPEC-0243, direct
relations).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_run.ts:typescript_preview:374b87a1 -> exposed
```

## Must Not

- Lose the credit of a test that runs the function through an object.
- Infer a runtime mutation result from static evidence.
