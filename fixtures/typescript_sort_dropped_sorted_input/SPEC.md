# Fixture: typescript_sort_dropped_sorted_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680.

## Given

`ordered` returns `[...xs].sort((a, b) => a - b)`, edited to `[...xs]`; the sort is dropped. The test asserts `expect(ordered([1, 2, 3])).toEqual([1, 2, 3])`, an input that is already sorted, on which both versions return `[1, 2, 3]`.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `weakly_exposed` finding with the rule 18 reason: the asserted literal call returns the same array on the old and the new returned expression, and a reversed probe input tells them apart, so the exact assertion does not observe the edit (#19680).

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to [[1,2,3],[1,2,3]].

## Must Not

- Report `exposed` for an assertion on an input both versions agree on.
- Infer a runtime mutation result from static evidence.
