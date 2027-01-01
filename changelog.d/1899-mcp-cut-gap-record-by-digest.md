<!-- section: Added -->
- MCP `ripr_get_gap` records cut by the observed-value or related-test caps now carry `item.full_record` (digest, size and the next call), and the new optional `cursor` argument reads the complete record in bounded chunks. A cursor from another snapshot is refused as `stale_snapshot`. (#1698, #1899)
