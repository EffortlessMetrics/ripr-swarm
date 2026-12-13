<!-- section: Fixed -->
- A Python boundary change on a parameter that the function rebinds only under
  a guard no test call takes (`if unit == "K": n = n // 1024` with tests that
  never pass `"K"`) is now placed from the call's literal like an unrebound
  parameter, so a test whose input is off the boundary reads `weakly_exposed`
  instead of `exposed` (#18203).
