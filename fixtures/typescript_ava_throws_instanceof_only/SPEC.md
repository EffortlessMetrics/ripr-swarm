# Fixture: typescript_ava_throws_instanceof_only

Spec: RIPR-SPEC-0243

Additional contract: #17576.

## Given

The same change as `typescript_ava_throws_instanceof_message` (`'Mapper function is required'` becomes `'Mapper function required'`), but the AVA test asserts only `t.throws(() => requireMapper(undefined), {instanceOf: TypeError})`. The class is `TypeError` on both versions, so the test passes on both (checked with AVA 6 on node 22).

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed` with a broad error oracle, never `exposed`, and the next step names `t.throws` / `t.throwsAsync`, not Jest `toThrow`. The honesty corpus independently rejects promotion to `exposed`.

## Must Not

- Credit an `instanceOf` check without a message for a message change.
- Tell the user to add a payload to Jest `toThrow` in an AVA suite.
- Infer a runtime mutation result from static evidence.
