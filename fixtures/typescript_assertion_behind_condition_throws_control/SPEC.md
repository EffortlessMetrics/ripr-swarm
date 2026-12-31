# Fixture: typescript_assertion_behind_condition_throws_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22932.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test reads the text for 11, throws when it is `big`, and checks it.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding stays `exposed`: the test throws before the change.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> exposed
```

## Must Not

- Withdraw credit when the other way through the condition fails the test.
- Infer a runtime mutation result from static evidence.
