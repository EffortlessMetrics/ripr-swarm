<!-- section: Fixed -->
- MCP `ripr_get_gap` now reads `source_currentness: "not_checked"` for an item bound to no seam whose finding matched more related-test rows than it kept, and `ripr_get_top_limitation` and `ripr_prepare_repair` carry a limitation line saying so. Before, an edit to a related test outside the kept rows was served as `candidate_current`. (#21582)
