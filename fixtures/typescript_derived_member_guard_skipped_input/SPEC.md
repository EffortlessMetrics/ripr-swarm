# Fixture: typescript_derived_member_guard_skipped_input

Spec: RIPR-SPEC-0243

## Given

The only test calls `size({ kind: 7 })` and expects the fallthrough value
`2`. The owner first declares `const base = 2;` and `const kind = opts.kind;`,
then tests `typeof kind === 'string'`. The diff adds one to the value
returned inside that arm.

## When

Analyze the edit in `diff.patch` with the TypeScript adapter.

## Then

The return-value finding on line 5 is `reachable_unrevealed`. Only inert
declarations run before the guard, so `kind` still holds the literal's
numeric own property and this call skips the string arm. Changing the
returned length cannot affect its assertion.

```expected-classes
probe:src_size.ts:typescript_preview:dcfac068 -> reachable_unrevealed
```

## Must Not

- Credit an assertion on the fallthrough value to the changed calculation.
- Exclude the arm when a statement before the guard could write, call or
  rebind, or when the argument is a binding rather than a literal.
