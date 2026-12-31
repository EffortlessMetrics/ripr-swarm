# Fixture: typescript_object_state_block_entered_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21640.

## Given

`Box.add` in `src/m.ts` gains a block that empties a full box.
The only test adds five items to a box for five.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding on `this.flush();` stays `exposed`: the fifth item empties the box
and the assertion compares what is left.

The honesty corpus keeps this control credited.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` fails before the change and passes after it.

```expected-classes
probe:src_m.ts:typescript_preview:c186a71d -> weakly_exposed
probe:src_m.ts:typescript_preview:e706b4a8 -> exposed
probe:src_m.ts:typescript_preview:e31a23ec -> weakly_exposed
```

## Must Not

- Withdraw credit from a test that fills the box and reads it.
- Infer a runtime mutation result from static evidence.
