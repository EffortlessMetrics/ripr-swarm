<!-- section: Fixed -->
- Windows: `ripr` now runs commands on a 16 MiB thread, so parsing source
  can no longer abort with a stack overflow on the 1 MiB main thread, as
  `ripr agent repair` did on a small Python file (#19665, #19667).
