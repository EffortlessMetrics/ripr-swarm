# RIPR-SPEC-0243 addendum: a getter whose property a test sets

**Rule 5, for a getter (#23432).** `cart.total = 3` replaces a method called
`total`. It does not replace a getter: the assignment runs the setter, and has
no effect or throws where the class has none. So a test file that only assigns
the property keeps its relation to the getter, in the assigning test and in
every other one.

The relation is still refused when the file does more with the name: a spy, a
stub, `Object.defineProperty`, `Object.assign`, a write to a prototype or a
`delete`. It is refused as well when the class's own file may define properties
from outside a class body, because a setter can put a plain property on its
instance (`Object.defineProperty(this, "total", ..)`).

The target of a plain `=` is no read of the getter: a test that only sets the
property relates to nothing. `cart.total += 1` reads it first.

Known limit: a setter that hands its instance to a function of another module,
which defines the property there, is not seen.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/tests_extract.rs`,
  `member_replacement_names`, records a name that is only assigned.
- `crates/ripr/src/analysis/language/typescript/related_tests.rs`,
  `getter_replaced_in_test`, reads it.
- `crates/ripr/src/analysis/language/typescript/loaded_module_prototype_writes.rs`
  drops the record when a loaded module replaces the member.
