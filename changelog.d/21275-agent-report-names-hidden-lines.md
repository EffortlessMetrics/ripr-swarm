<!-- section: Changed -->
- `ripr check --format agent` names the lines it does not print as `FILE:LINE`,
  with unconfirmed gaps apart, instead of pointing at the full JSON. The MCP
  tools send an agent to the repair card only for an item that is ready for one,
  and a repair held by an uncommitted file now says that a test written by hand
  needs no commit (#21275).
