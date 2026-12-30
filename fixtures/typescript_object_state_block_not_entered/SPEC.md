# Fixture: typescript_object_state_block_not_entered

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #21640.

## Given

`Box.add` in `src/m.ts` gains a block that empties a full box.
The only test adds one item to a box for five.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding on `this.flush();` is `weakly_exposed`: one item never fills the
box, so no tested call runs the block (RIPR-SPEC-0243, objects that change).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:c186a71d -> weakly_exposed
probe:src_m.ts:typescript_preview:e706b4a8 -> weakly_exposed
probe:src_m.ts:typescript_preview:e31a23ec -> weakly_exposed
```

## Must Not

- Credit a block that no tested call runs.
- Infer a runtime mutation result from static evidence.
