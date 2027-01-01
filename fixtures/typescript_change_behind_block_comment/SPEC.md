# Fixture: typescript_change_behind_block_comment

Spec: RIPR-SPEC-0243

Additional contract: #22886.

## Given

`surcharge` in `src/surcharge.ts` changes its limit from 10 to 11, on a line that
starts with a block comment.
The only test asks far above both limits.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The comparison has a finding, and the finding names the missing value 11.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_surcharge.ts:typescript_preview:d17aa0ee -> weakly_exposed
```

## Must Not

- Leave out a changed line because a comment stands in front of its code.
- Infer a runtime mutation result from static evidence.
