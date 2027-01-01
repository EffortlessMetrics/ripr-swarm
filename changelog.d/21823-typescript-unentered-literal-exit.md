<!-- section: Fixed -->
- TypeScript: a changed `return <literal>` in a branch no test enters no longer
  reads `exposed` when every check on the function is an exact assertion that
  expects a different value, even if the function's other returns are computed.
  A function that may call itself, and one the tests may also reach any other
  way, keep their verdict. A lookup that returns only literals now follows the
  same rule, so a check such as `toBeLessThan(0)` keeps its credit (#21823).
