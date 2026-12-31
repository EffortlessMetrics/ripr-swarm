# Fixture: typescript_broken_limit_loop_far_inputs_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #23586.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test loops over 12 and 20, for which both versions return the same text.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: no input reaches the moved limit.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before and after the change.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> weakly_exposed
```

## Must Not

- Give credit for a test that passes on both versions.
- Infer a runtime mutation result from static evidence.
