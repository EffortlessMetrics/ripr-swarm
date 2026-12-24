<!-- section: Fixed -->
- MCP `ripr_get_gap`, `ripr_get_top_limitation` and `ripr_prepare_repair` now refuse a Python, TypeScript or JavaScript item as `stale_snapshot` when its source file, fix-site file or a related test changed after `ripr_refresh`, as they already did for Rust; a file that could not be compared reads `source_currentness: "not_checked"` instead of `candidate_current`. (#20432)
