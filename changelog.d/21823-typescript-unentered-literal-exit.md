<!-- section: Fixed -->
- TypeScript: a changed `return <literal>` in a branch no test enters no longer
  reads `exposed` when every check on the function is an exact assertion that
  expects a different value, even if the function's other returns are computed.
  A function that may call itself, and one the tests also use any other way,
  keep their verdict (#21823).
