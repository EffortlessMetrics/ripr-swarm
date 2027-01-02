# RIPR-SPEC-0243 addendum: objects that a source module makes from a class

**Caller reach (#23638).** The walk back from a changed function to a test that
uses its callers (#21293) goes from a method to what a function of a source
module makes from the class, as in yup's `create(spec)` with its `return new
ObjectSchema(spec)`, and to an object it exports (`export const app = new
App()`). The method belongs to that function's value: a test that takes the
method from `object({ .. })`, or from a variable set to it, counts, and one that
calls the function and takes another member does not. A subclass keeps the rules
it has. The reading does not check that the function gives back the object it
makes, so it gives no credit and relates no test. It turns "no test path" into
"cannot tell" and names the file.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/caller_reach.rs`,
  `declarations_using`.
