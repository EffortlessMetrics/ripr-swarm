# Fixture: typescript_no_break_space_entered_guard_control

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #22792.

## Given

`src/size.ts` has no-break spaces (U+00A0) between its tokens. The changed line
is the return inside `if (Array.isArray(x))` (`1` to `99`). The only test calls
`size([7])`, which enters that branch.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `exposed`, as with ordinary spaces (RIPR-SPEC-0243, source text).

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and fails after it.

```expected-classes
probe:src_size.ts:typescript_preview:bc05f97e -> exposed
```

## Must Not

- Lose the credit of a good test over how its code is spaced.
- Infer a runtime mutation result from static evidence.
