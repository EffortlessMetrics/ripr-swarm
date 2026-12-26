# Fixture: typescript_sort_dropped_unsorted_input

Spec: RIPR-SPEC-0243

Additional contract: RIPR-SPEC-0108; #19680.

## Given

`ordered` returns `[...xs].sort((a, b) => a - b)`, edited to `[...xs]`; the sort is dropped. The test asserts `expect(ordered([3, 1, 2])).toEqual([1, 2, 3])`, an unsorted input.

## When

Analyze the committed change in `diff.patch` with the TypeScript-family adapter.

## Then

One `exposed` finding: the old expression returns `[1, 2, 3]` and the new one `[3, 1, 2]` on the asserted input, so rule 18 does not withhold credit (#19680 control).

Separate executed evidence (not a ripr claim): node evaluates the old and the new expression on the asserted input to [[1,2,3],[3,1,2]].

## Must Not

- Withhold credit from an assertion on an input the edit changes.
- Infer a runtime mutation result from static evidence.
