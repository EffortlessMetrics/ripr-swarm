<!-- section: Changed -->
- `ripr check`'s `Write a test for it:` block names the inputs its test stub
  already holds, on one line above the command, for example
  `Inputs from the changed code: amount = 100, discount_threshold = 100`.
  It is the line `ripr agent stub` prints for the same stub, so the boundary
  value is visible without running a second command. A stub that derived no
  input, a changed constant's consumer stub and the `--seam-id` form print the
  command alone. Human output only; no class, readiness,
  route or JSON field changes (#20283).
