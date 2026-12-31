# Fixture: typescript_assertion_behind_its_condition

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22932.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test reads the text for 11 and checks it only when it is the
expected one.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is not `exposed`: the test passes over the assertion before the
change and passes after it (RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> weakly_exposed
```

## Must Not

- Keep credit for an assertion that a condition keeps from failing.
- Infer a runtime mutation result from static evidence.
