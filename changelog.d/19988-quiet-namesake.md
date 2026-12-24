<!-- section: Fixed -->
- `ripr` no longer ends a test run at a quiet module namesake: a call spelled
  `n::finish(0)` beside an exiting top-level `fn finish` names the module's
  function, so the pins after it keep their credit (#19988).
