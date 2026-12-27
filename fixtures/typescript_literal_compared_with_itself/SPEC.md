# Fixture: typescript_literal_compared_with_itself

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; RIPR-SPEC-0243 rule 18 as amended for
#21629, literal assertions.

## Given

`plural` changes `n === 1` to `n <= 1`, which differs only for `n` at or below
`0`. Exact tests pin `plural(1)` and `plural(3)`. A third test calls
`plural(0)`, discards the result, and compares `"0 items"` with `"0 items"`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The third assertion holds no owner result, so it does not change what the
other two show: both pass on either version.

```expected-classes
probe:src_plural.ts:typescript_preview:a77492d4 -> weakly_exposed
```

The honesty corpus independently requires the finding not to be promoted,
even if the golden report is regenerated.

## Must Not

- Report `exposed` because a discarded call passes the value that would have
  told the two versions apart.
- Infer a runtime mutation result from static evidence.
