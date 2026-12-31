# Fixture: typescript_broken_limit_loop_notices

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23586.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test is older than the change: it loops over 11 and 12 and expects the
old text for both.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`: the assertion holds for 11 on the old code alone, so
the test fails on the change (RIPR-SPEC-0243, running both versions).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> exposed
```

## Must Not

- Withhold credit because the test expects what the old code returned.
- Infer a runtime mutation result from static evidence.
