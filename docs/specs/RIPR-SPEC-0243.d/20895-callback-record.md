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
2. Exactly one line of the changed statement was replaced, and the old and
   the new statement are each one of the following, with the same effect:
   - a `push`, standing as a whole statement, onto `this.name` or a `const`
     array that the owner file declares once as `[]`, does not export and
     otherwise only pushes onto. Neither its elements nor its length are read,
     so the pushed arguments and their number do not matter. The file has no
     `extends`; for a field, `this` is only a member base and the file builds
     no instance of its own classes;
   - `console.log`, `info`, `debug`, `warn` or `error`, where the file uses
     `console` only for those calls;
   - `Object.defineProperty` of `name` or `displayName` on a parameter that is
     annotated as a function or called in the file's enclosing function, as
     the file's only `defineProperty`. The descriptor is a `get` arrow or a
     `value`, with at most `configurable: true`; old and new name the same
     parameter and key. Neither the file nor a relative module it loads reads
     or destructures `name` or `displayName`, a `!fn.name` guard included.
     A loaded module with any of the computed or whole-object reads listed
     below keeps the earlier reading too.

   For a `push` onto a field, every value another module supplies (`import`,
   `require`, and locals built from one) is only called directly, never stored
   on a field or a member, handed on or used another way; the file has no
   decorator, computed class member, `import(..)`, `prototype`, `__proto__` or
   `setPrototypeOf`.

   For `push` and `defineProperty` the owner file also has no computed access
   other than a numeric index, no `Object.keys`/`values`/`entries`/`assign`,
   `JSON.stringify`, object spread or rest, `for..in`, `eval` or `Reflect`.
   Arguments are literals and parameters. A parameter is joined with `+` or
   put in a template only when annotated `string`, `number` or `boolean`; no
   `.length` or other member of a parameter is read. A getter body may be any
   expression. The statement owns its lines, and only the function's final
   `return` may `return` or `throw` after it.

The reading only withdraws credit. It needs the old line: an added statement
keeps the earlier reading. Not followed: a module loaded by a loaded module,
a package import, and a setup file or loaded module that replaces a method
(`console.debug`, `Array.prototype.push`).
