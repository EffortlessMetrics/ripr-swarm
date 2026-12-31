# Fixture: typescript_moved_limit_loop_notices

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22921.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test loops over 10 and 11 and expects the same text for both.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the assertion holds for 11 on the changed code alone
(RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> exposed
```

## Must Not

- Withhold credit because a loop fills in the input.
- Infer a runtime mutation result from static evidence.
