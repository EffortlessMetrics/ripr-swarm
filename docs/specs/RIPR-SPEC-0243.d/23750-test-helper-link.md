# RIPR-SPEC-0243 addendum: a test that runs the owner through a one-expression helper of its own file

**After the heuristic relations of RIPR-SPEC-0027 (#23750).** A test body that
does not name the changed function is related to it as `test_helper_call` when

- the test's file declares, at the top level and once, `const h = (..) =>
  expression;` with an expression body, not a block;
- that expression names the changed function the way a test body must to be
  related at all (its own name, or the local name of an import that resolves
  to its module); and
- the test body calls `h(..)` as a bare name, outside strings and comments, and
  does not declare `h` itself.

`const setUp = (n) => renderHook(() => useCounter(n))` is the shape this reads.
A helper with a block body, a `function` declaration, a name declared twice, a
member call (`kit.setUp(..)`) and a helper that names another function link
nothing.

The link names the test and lends no oracle credit: `test_helper_call` is not an
oracle-eligible relation, so no assertion of the test is read through it and the
finding is never `exposed` by it. When every related test of a finding is linked
this way, the finding reads `static_unknown` with `transitive_reach_unresolved`,
as the caller-reach rule (#21293) reads it, and its first missing line gives the
number of such tests, their files (three at most, then a count) and the first
test with its line. Beside a test that calls the function itself, the helper
tests are not listed and that test keeps its reading.
