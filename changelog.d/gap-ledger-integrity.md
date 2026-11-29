<!-- section: Fixed -->
- Gap-decision ledgers now reject unsupported `schema_version` values and
  unknown receipt movement tokens instead of silently misparsing them; canonical
  `unchanged` receipt movement feeds the published unchanged counter, the
  summary discloses unknown/unclassified records, and PR summaries preserve
  absent receipt counters as `not_available` rather than coercing them to zero
  (#16512, #16513, #16533).
