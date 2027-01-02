# RIPR-SPEC-0243 addendum: a test that lists the functions of a module

**Narrows the rule for other tests of the owner's module (#23164).** Any use of
`Object.values(lib)` or `Object.entries(lib)`, and any call under a worked out
key beside `Object.keys(lib)`, used to keep the credit of a changed function.

Such a use now keeps nothing when ripr can read all that is done with the
functions, and it is only this:

- the list is counted (`.length`, `toHaveLength`), or only the names are used;
- a function is asked for its `typeof`, `length` or `name`;
- the functions are called, but the result is dropped, checked with
  `toBeDefined`, or reduced to its `typeof`;
- the functions are called with written arguments for which the changed function
  returns the same value on both versions, or the test replaces its module.

The credit stays when anything else is done with a function or the list:
`reduce`, `find`, a filter that calls, an index, a condition on the name, a
collection, or a helper in another file. A module loaded with `import()` or
`require()` keeps the older rule too.
