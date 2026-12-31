# RIPR-SPEC-0243 addendum: a field written by a function that returns nothing

**Withdraw rule (#23392).** A changed `x.field = value;` reads like a field of the returned value, so an
exact check that calls the function confirms it. A function without a
`return value` hands nothing back: `expect(run((q) => { q.clear(); })).toBe(0)`
sees nothing of `task.gone = true` in `clear`. Such a check confirms the change
only when the test file names the field, compares with an imported value or
uses a snapshot. The rule reads one plain `=` to a field of a local or
module name of the changed function's file. A field of `this`, a field of a
parameter, a getter, a setter, a constructor, a generator and an arrow function
with an expression body keep the reading they had.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/void_owner_write.rs` reads the
  write, the function and the test file; `classifier.rs` asks it before a call
  in an exact check counts.
