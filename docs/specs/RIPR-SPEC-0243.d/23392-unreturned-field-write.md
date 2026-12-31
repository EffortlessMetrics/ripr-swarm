# RIPR-SPEC-0243 addendum: a field written by a function that returns nothing

**Withdraw rule (#23392).** A changed `x.field = value;` reads like a field of the returned value, so an
exact check that calls the function confirms it. A function without a
`return value` hands nothing back: `expect(run((q) => { q.clear(); })).toBe(0)`
sees nothing of `task.gone = true` in `clear`. Such a check confirms the change
only when something may show the field:

- the test file names it, compares with an imported value, uses a snapshot or
  loads another module of the workspace;
- other code of the function's file, or of a module that file loads directly or
  through others, reads it (`pending()` counts the jobs that
  are not `gone`), or such a file spreads an object or hands one to `JSON`,
  `Object` or `structuredClone`. A type member and another plain write of the
  field are no read. An import that leads neither to a file nor to a declared
  package counts as a reader.

The rule reads one plain `=` to a field of a local or
module name of the changed function's file. A field of `this`, a field of a
parameter, a getter, a setter, a constructor, a generator and an arrow function
with an expression body keep the reading they had.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/void_owner_write.rs` reads the
  write, the function, its file and the test file; `classifier.rs` asks it before a call
  in an exact check counts.
