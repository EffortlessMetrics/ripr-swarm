# Fixture: typescript_test_local_value_helper_off_boundary

Spec: RIPR-SPEC-0243

Additional contract: #17569.

## Given

The same `badgeText` edit and `textFor` value helper as `typescript_test_local_value_helper`, but the test asserts `expect(textFor(3)).toBe("3")`, an input that never reaches the changed arm.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `reachable_unrevealed` (#20697), the same as `expect(badgeText(3)).toBe("3")` written inline: reading through the helper adds reach, not discrimination the literal input does not give. The advice asks
for an input that makes `n > 9` hold.
The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

## Must Not

- Credit a value-helper call whose literal input cannot tell the two versions apart.
- Infer a runtime mutation result from static evidence.
