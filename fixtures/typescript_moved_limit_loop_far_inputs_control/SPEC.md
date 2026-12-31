# Fixture: typescript_moved_limit_loop_far_inputs_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22921.

## Given

`size` in `src/size.ts` moves its limit from 10 to 11.
The only test loops over 20 and 30 and expects the same text for both.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both versions give the same text for 20 and 30.

The honesty corpus keeps this control uncredited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_size.ts:typescript_preview:5445be6c -> weakly_exposed
```

## Must Not

- Grant credit because a loop reaches the changed line.
- Infer a runtime mutation result from static evidence.
