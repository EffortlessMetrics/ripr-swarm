# RIPR-SPEC-0243 addendum: prototype members written in a loop over a list

**Prototype writes (#23682).** A write to a prototype under a computed key may
replace any method, so it withholds every method of the file (#18227, #19460).
When the key is the variable of a loop over a written list, it can only be one
of the names there, and only those members count as replaced:

- `for (const m of ['a', 'b'])`, `['a', 'b'].forEach((m) => ..)` and
  `forEach(['a', 'b'], function (m) { .. })`, with the write inside the loop;
- a key that is the variable itself or a template around it (`` `on${m}` ``),
  also under a cast;
- every item a string literal, and nothing between the loop and the write that
  could give the variable another value.

`Object.defineProperty(X.prototype, key, descriptor)` and
`Object.defineProperties(X.prototype, ..)` replace nothing when each descriptor
only sets `enumerable`, `configurable` or `writable`.

Any other computed key withholds as before: a list held by a variable, a spread
or a nested list, `map` or `for..in`, a second loop that binds the same name, and
a write after the loop.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/prototype_write_guard/listed_keys.rs`
  (`listed_members`, `only_sets_flags`).
