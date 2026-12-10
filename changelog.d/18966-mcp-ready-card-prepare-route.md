<!-- section: Fixed -->
- `ripr_get_repair_card` now names `ripr_prepare_repair` as `repair_route`
  on a repair-ready card. The card's own next action is a CLI command, and
  its MCP detail routes only read evidence, so an agent using only MCP had no
  way to start the repair from the card (#18966).
