# RIPR-SPEC-0243 addendum: a test that runs the owner through a one-expression helper of its own file

**After the heuristic relations of RIPR-SPEC-0027 (#23750).** A test body that
does not name the changed function is related to it as `test_helper_call` when

- the test's file declares at the top level `const h = (..) => expression` with
  one declarator and an arrow whose body is an expression, not a block, and
  which is not `async`;
- the whole file uses the name `h` only as that declaration and as direct calls
  `h(..)` or `h<T>(..)`, so nothing rebinds, shadows, compares, passes on or replaces it;
- the expression holds a call whose callee is the bare local name of an import
  of the changed function's module (`useCounter(..)`, read from the parsed
  code, so a name in a string, a pattern, a type or a method definition is no
  call), that import is not a namespace import, and nothing inside the helper
  binds that name (a parameter, an inner parameter, a local);
- the file does not mock the changed function's module, holds no `spyOn(` or
  `replaceProperty(` whose first argument is anything but a runtime global
  (`console`, `window`, `document`, `global`, `globalThis`, `process`,
  `navigator`, `Date`, `Math`, `localStorage`, `sessionStorage`), spells
  neither word in any other way (an import of `spyOn`, `jest.spyOn` held as a
  value), and holds no plain assignment `.name =` to a member named like the
  changed function; and
- the test body calls `h(..)` outside strings and comments.

`const setUp = (n) => renderHook(() => useCounter(n))` is the shape this reads.
The helper is read from the parsed file, once per file, so a missing semicolon
does not join it to the next statement. A helper with a block body, a `let`, a
`function` declaration, an `async` helper, an exported helper, a helper inside
`describe`, one imported from another file, a helper that names the function in a type or passes it on without
calling it, and a helper that calls another function link nothing. A changed
method of a class is not linked.

The link names the test and lends no oracle credit: `test_helper_call` is not an
oracle-eligible relation, so no assertion of the test is read through it and the
finding is never `exposed` by it. When every related test of a finding is linked
this way, the finding reads `static_unknown` with `transitive_reach_unresolved`,
as the caller-reach rule (#21293) reads it, and its first missing line gives the
number of such tests, their files (three at most, then a count) and the first
test with its line. Beside a test that calls the function itself, the helper
tests are not listed and that test keeps its reading. Beside a call of a
default object's member that already reads unknown, the finding keeps that
reading. The page a helper-linked test renders is not worked out
(RIPR-SPEC-0471 leaves such a test out), so `render(h(1))` with an exact
query earns no reading either. The link says that the helper leads to the function, not that it
runs: a call of the helper in an inner function the test never calls, and a
call of the function in a callback the helper never runs, still link the test.

Known limits. The refusals above read text, so other ways to replace a member
are not seen and such a file still links: a computed or compound member
assignment (`m['name'] =`, `.name ??=`), `Object.assign`,
`Object.defineProperty`, `Reflect.set`, a stub library (`sinon.stub`), and a
local that shadows a runtime global's name. A spy on another object
(`Storage.prototype`, another module) refuses the whole file. Some real calls
of a helper are not recognised as calls and leave the helper unread:
`cond ? await h(1) : x`, `case h(1):`. `new h(1)` counts as a call. None of
these changes a finding's class; a wrong link names a test under an unknown
reading.
