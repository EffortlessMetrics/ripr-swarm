# Fixture: typescript_erased_syntax_edit

Spec: RIPR-SPEC-0027

## Given

- `src/value.ts` casts, asserts non-null and narrows literals in four
  functions. The diff removes `as any` and `!`, adds `as const` and rewrites
  `as number` to `as any`. It also changes `total > 100` to `total >= 100`.
- A Vitest test calls each function and no test passes exactly `100`.

## When

```bash
cargo xtask fixtures typescript_erased_syntax_edit
```

## Then

- The four edits of erased syntax have no finding: the emitted JavaScript is
  the same.
- The changed comparison keeps its finding.

```expected-classes
probe:src_value.ts:typescript_preview:5b0edf17 -> weakly_exposed
```

## Must Not

- Report an edit of a cast, `!` or `as const` as `exposed`.
- Drop the finding of the changed comparison beside them.
- Use mutation-runtime outcome vocabulary reserved for real mutation execution.
