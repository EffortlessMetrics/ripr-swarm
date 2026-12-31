# RIPR-SPEC-0243 addendum: a test-local record of callback runs

It narrows the effect target rule (#18059) of
[RIPR-SPEC-0243](../RIPR-SPEC-0243-typescript-oracle-and-reach-rules.md).

**A local filled only by the test's own callbacks does not witness an
unrelated effect (#20895).** `h.hook('a', () => { order.push('first') });
h.run(); expect(order).toEqual([..])` reads whether, in what order and how
often the callbacks ran. It does not confirm a side-effect or call-deletion
change, with `toEqual` or `toBe`, when both of these are shown. Otherwise the
earlier reading stands.

1. The test is straight line code: literal locals; instances or calls of the
   owner's module (the test's other imports are runner modules only, a
   constructed class is only constructed and called anywhere in the test file,
   and no module is mocked); calls handed literals and inline callbacks; and
   assertions of a literal local (or its `length`) against literals. A
   callback only writes literals to those locals (`push`, `unshift`, `++`,
   `--`, `=`, `+=`), and the asserted local is one of them.
2. The old and the new changed statement are each one of:
   - `push` onto `this.name` or a `const` array that the owner file declares
     once as `[]` and otherwise only pushes onto, with `this` used only as a
     member base or a `.bind` argument and no `extends` in the file;
   - `console.log`, `info`, `debug`, `warn` or `error`, where the file uses
     `console` only for those calls;
   - `Object.defineProperty` of `name` or `displayName` (or `''`) on a
     parameter, as the file's only `defineProperty`, where neither the file
     nor a relative module it loads reads that property (`if (!fn.name)`
     aside).

   Arguments are literals, parameters, their `length`, templates and `+` of
   those (a getter body may be any expression). The statement owns its lines,
   and only the function's final `return` may `return` or `throw` after it.

The reading only withdraws credit. It needs the old line: an added statement
keeps the earlier reading. Not followed: a module loaded by a loaded module,
a package import, a setup file that replaces a method, and the other lines of
a multi-line statement when several of them changed.
