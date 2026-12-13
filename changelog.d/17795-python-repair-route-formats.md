<!-- section: Fixed -->
- A weak Python preview finding without a repair card no longer loses its
  suggested test and verify command outside human and JSON output. The
  agent `explain` record (and `check` limited records) print them on a
  `place=` line, with the missing-check guidance on `advice=` in `explain`,
  leaving `missing=` for concrete values. `explain` ends in `open=` instead
  of saying no test-side gap is offered, GitHub annotations name the route,
  and SARIF carries `properties.python_repair_route` and leads its message
  with the missing check (#17795).
