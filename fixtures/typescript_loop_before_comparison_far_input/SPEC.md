# Fixture: typescript_loop_before_comparison_far_input

Spec: RIPR-SPEC-0246

Additional contract: RIPR-SPEC-0108; #21365.

## Given

`bulk(units, on)` in `src/m.ts` counts boxes in a loop over `units` and then
returns `units > 1000 && on`. The change turns `>` into `>=`.
The only test asserts `expect(bulk(3)).toBe(false)`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: both comparisons are false for 3, and the
loop only reads `units` (RIPR-SPEC-0246 rule 11, an input the edited
comparison treats alike).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is re-blessed.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:99edfe24 -> weakly_exposed
```

## Must Not

- Credit a far input because a loop above the comparison reads it.
- Infer a runtime mutation result from static evidence.
