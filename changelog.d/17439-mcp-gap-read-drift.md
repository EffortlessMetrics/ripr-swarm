<!-- section: Fixed -->
- For Rust items, `ripr_get_gap`, `ripr_get_top_limitation` and their
  `ripr://gap/...` resources refuse with `stale_snapshot` when the item's
  file, fix-site file or a related test changed on disk after `ripr_refresh`,
  like the repair card and `ripr_prepare_repair`, instead of serving the old
  "missing discriminator" evidence as current. Python and TypeScript items
  are not checked for changes yet (#17439).
