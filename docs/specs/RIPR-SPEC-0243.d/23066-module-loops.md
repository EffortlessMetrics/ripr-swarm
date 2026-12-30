# RIPR-SPEC-0243 addendum: a test that runs a whole module without naming its functions

**Extends the rule for other tests of the owner's module (#23066).** A changed
function keeps `exposed` when another test may run it. A test that loads the
whole module (`import * as lib from ".."`) may do so without writing the name.
It counts as such a test when it:

- lists the members (`Object.keys(lib)`, `Object.getOwnPropertyNames(lib)`,
  `Reflect.ownKeys(lib)`, `key in lib`) and reads one under a worked out key
  (`lib[key]`, `Reflect.get(lib, key)`);
- takes all of them (`Object.values(lib)`, `Object.entries(lib)`, `{ ...lib }`
  inside another expression);
- hands the module to a function (`runAll(lib)`), other than `expect`;
- reads a member under a key put together in place (`lib["cla" + "mp"]`).

A cast (`(lib as any)`, `<any>lib`) and a name for the module or its copy
(`const all = { ...lib }`) change nothing. `typeof lib[key]`, `Object.keys(lib)`
alone, a quoted key and `lib.other(5)` run no unnamed function.

The rule credits no test. It only keeps ripr from withdrawing credit where it
cannot tell what the other test runs.
