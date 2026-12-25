# Fixture: typescript_typeof_member_guard_skipped_input

Spec: RIPR-SPEC-0243

## Given

The only test calls `size({ kind: 7 })` and expects the fallthrough value
`2`. The first statement tests `typeof opts.kind === 'string'`. The diff
adds one to the length returned inside that arm.

## When

Analyze the edit in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding on line 3 is `reachable_unrevealed`. The literal
object supplies a numeric own property, so this call skips the string arm.
Changing the length calculation cannot affect its assertion.

```expected-classes
probe:src_size.ts:typescript_preview:07c0f799 -> reachable_unrevealed
```

## Must Not

- Credit an assertion on the fallthrough value to the changed calculation.
- Exclude the arm for a literal string property or an unknown object binding.
