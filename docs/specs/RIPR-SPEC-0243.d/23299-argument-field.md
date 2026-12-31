# RIPR-SPEC-0243 addendum: a field set on an argument is read after the call

**Rule 17b, after rule 17 (#23299).** When the changed line sets a field of a
parameter (`o.b = 3`, `o.n += 1`, `o.n++`, `o.c.b = 3`), the value leaves the
owner in its argument. An exact assertion (`toBe`, `toEqual`, `toStrictEqual`)
on that field, or on the whole object, is a strong witness when the new version
alone gives the value it expects. Both versions are run on the arguments the
test writes, with the changed statement returning its value.

The test makes the object from a literal, hands it to the owner in one
statement of its own, and otherwise only names it in `expect(..)`; the assertion
stands after the call in the same block. The owner uses the parameter for field
reads, field assignments and `return o` alone, sets the field once, and calls
nothing on it. An object handed over in two arguments
(`f(o, o)`), a guard the input does not enter, a value both versions agree on,
an object with a getter or a setter, and an expression the reader does not know
give no credit, and the finding keeps its ordinary reading.

A typed declaration in the test (`const xs: number[] = []`) is read like an
untyped one, here and where a check beside a changed `push` or `set` is judged
(#21457).

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/effect_on_argument.rs` reads
  the write and the assertion; `version_run.rs` runs the two versions;
  `classifier/unseen_change.rs` records the pins.
