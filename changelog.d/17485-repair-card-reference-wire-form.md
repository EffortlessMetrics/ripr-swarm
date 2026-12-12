<!-- section: Changed -->
- The repair card (`ripr agent card`, the editor and MCP `ripr_get_repair_card`)
  no longer writes detail-reference fields that state nothing: an unavailable
  family carries its reason without `route: null`, a digest of nothing or
  `omitted_bytes: 0`, and a routed family carries no `unavailable_reason: null`.
  Readers treat an absent field as that value; card identity and the
  `repair_card.v1` schema are unchanged. On MCP, `mcp_detail_routes` is now one
  entry naming `ripr_get_gap` and the id once with the routes in `cli_routes`,
  instead of one entry per route under `cli_route` (#17485).
