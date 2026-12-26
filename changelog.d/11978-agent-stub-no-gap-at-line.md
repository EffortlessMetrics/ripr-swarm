<!-- section: Changed -->
- `ripr agent stub --at FILE:LINE` no longer substitutes another line's gap
  on its own: when the line has no stubbable gap it exits 3 with
  `no_gap_at_line`, naming the nearest one, and writes nothing. Pass
  `--nearest` for the previous behavior. The `rust_test_stub` schema is now
  `0.5`, with an `at_target` object naming the requested and nearest lines.
  The MCP `stub_route` names no command for such a line, and marks a route for
  another line with `at_target` (#11978).
