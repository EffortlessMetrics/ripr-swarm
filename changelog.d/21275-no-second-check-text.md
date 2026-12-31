<!-- section: Changed -->
- The agent report's `open=` line and the MCP answers for an item without a
  guided repair no longer ask for a second analysis after a test is written.
  They ask the agent to confirm that the test fails when the changed line is
  broken. `after_editing_tests` still names the refresh, now described as
  optional (#21275).
