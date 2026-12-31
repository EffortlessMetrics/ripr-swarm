<!-- section: Fixed -->
- Gate review scope: when exactly ten changed-line or changed-owner seams fill the
  ten-slot cap and a diff edits only a nested function, the enclosing outer
  function's gaps are still evaluated in the first stage instead of staying
  unevaluated with no cap warning or gate decision (#21632).