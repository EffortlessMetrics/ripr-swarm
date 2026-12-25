<!-- section: Changed -->
- Coding agents no longer stop when ripr cannot judge a changed line. The
  instructions `ripr init --agents` writes now ask for one bounded pass over
  those lines: keep the existing test if it already notices a broken line, or
  add one exact test where none does. `ripr check --format agent` names the
  lines it does not print, with unconfirmed gaps apart, instead of pointing at the full JSON, and the MCP
  tools send an agent to the repair card only for an item that is ready for one
  (#21275). Run `ripr init --agents <agent> --force` to refresh an existing
  block.
