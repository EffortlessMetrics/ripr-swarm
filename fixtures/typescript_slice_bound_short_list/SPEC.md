# Fixture: typescript_slice_bound_short_list

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #20844.

## Given

`f(xs)` in `src/m.ts` returns `xs.slice(0, 3)`; the change makes it
`xs.slice(0, 2)`.
The only related test asserts `expect(f([1])).toEqual([1])`.

## When

Analyze the committed change in `diff.patch` with the TypeScript adapter.

## Then

The finding is `weakly_exposed`: a list of one item is shorter than both
bounds, so the old and the changed
function return the same value for the tested input (RIPR-SPEC-0243, a change
the tested inputs cannot show).

The honesty corpus independently rejects promotion to `exposed`, even if the
golden report is regenerated.

Separate executed evidence, recorded when the fixture was added (vitest
5.1.2): `npx vitest run` passes before the change and after it.

```expected-classes
probe:src_m.ts:typescript_preview:3cb480ac -> weakly_exposed
```

## Must Not

- Credit a list that neither bound cuts.
- Infer a runtime mutation result from static evidence.
