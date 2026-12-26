# Fixture: typescript_inline_require_member_weak_oracle

Spec: RIPR-SPEC-0243

Additional contract: #17557.

## Given

The same change as `typescript_inline_require_member` (`result !== null` becomes `result === null`), and the same inline `require('../utils').hasLocalConfig(null)` call in the test, but the assertion is `expect(typeof require('../utils').hasLocalConfig(null)).toBe('boolean')`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The inline require links the test to `hasLocalConfig`, and the finding is `weakly_exposed`: the `typeof` check passes for both `true` and `false`, so linking the call adds reach without adding an oracle.

## Must Not

- Report `exposed` because the inline require now links the test.
- Infer a runtime mutation result from static evidence.
