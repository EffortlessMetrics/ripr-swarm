# RIPR-SPEC-0243 addendum: a test that runs the owner through a one-expression helper of its own file

**After the heuristic relations of RIPR-SPEC-0027 (#23750).** A test body that
does not name the changed function is related to it as `test_helper_call` when

- the test's file declares at the top level `const h = (..) => expression` with
  one declarator and an arrow whose body is an expression, not a block, and
  which is not `async`;
- the whole file uses the name `h` only as that declaration and as direct calls
  `h(..)` or `h<T>(..)`, so nothing rebinds, shadows, compares, passes on or replaces it;
- the expression calls the changed function by the local name of an import of
  its module (`useCounter(..)`), that import is not a namespace import, and no
  parameter of the helper has that name;
- the file does not mock the changed function's module; and
- the test body calls `h(..)` outside strings and comments.

`const setUp = (n) => renderHook(() => useCounter(n))` is the shape this reads.
The helper is read from the parsed file, once per file, so a missing semicolon
does not join it to the next statement. A helper with a block body, a `let`, a
`function` declaration, a helper inside `describe`, one imported from another
file, a helper that names the function in a type or passes it on without
calling it, and a helper that calls another function link nothing. A changed
method of a class is not linked.

The link names the test and lends no oracle credit: `test_helper_call` is not an
oracle-eligible relation, so no assertion of the test is read through it and the
finding is never `exposed` by it. When every related test of a finding is linked
this way, the finding reads `static_unknown` with `transitive_reach_unresolved`,
as the caller-reach rule (#21293) reads it, and its first missing line gives the
number of such tests, their files (three at most, then a count) and the first
test with its line. Beside a test that calls the function itself, the helper
tests are not listed and that test keeps its reading. A call of the helper in an
inner function the test never calls still links the test.
