# RIPR-SPEC-0243 addendum: a test that runs a whole module without naming its functions

**Extends the rule for other tests of the owner's module (#23066).** A changed
function keeps `exposed` when another test may notice the change. A test that
loads the whole module (`import * as lib from ".."`) may run it without writing
its name. It counts when it:

- goes over all members (`Object.keys(lib)`, `Object.getOwnPropertyNames(lib)`,
  `Reflect.ownKeys(lib)`, `Object.values(lib)`, `Object.entries(lib)`,
  `key in lib`, `test.each(Object.keys(lib))`) and calls each one, by its key,
  through `Reflect.get(lib, key)` or as the loop variable (`f(5)`);
- hands the module to a function of the same file, or of a file it imports,
  that does so;
- calls a member under a key put together of written parts
  (`"cla" + "mp"`), when that is the changed function or a caller of it.

A cast (`(lib as any)`, `<any>lib`) and a name for the module or its copy
(`const all = { ...lib }`) change nothing.

A loop with a cast, a helper, a copy or a worked out key does not count when:

- some members are left out: `filter` or a condition on the name, `slice`, an
  index, `break`, a `return` that ends the loop, a list that is changed
  (`keys.shift()`), or a copy with a key of its own (`{ ...lib, inc: other }`).
  Asking for the type (`typeof lib[key] === "function"`) leaves none out;
- nothing looks at the result: the call or the `map` around it stands alone, or
  only its `typeof` is read;
- the changed function returns the same value on both versions for the written
  arguments. A name in an argument stands for the value of its one `const`, of
  the list its loop goes over, of its `each` row, or for what a helper is
  handed; `inputs[key]` reads the row of the changed function;
- an argument holds a name of the file whose value is not read that way;
- the loop or the helper cannot be read.

A use of the changed function by its name (`lib.pick(5)`) in the same file is
judged as before; the loop beside it changes nothing about it.

`Object.values(lib)` and `Object.entries(lib)` on the plain name keep the older,
wider rule: any use of them keeps the credit.

The rule credits no test. It only keeps ripr from withdrawing credit where
another test may notice the change.
