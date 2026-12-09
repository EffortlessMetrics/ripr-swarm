<!-- section: Changed -->
- `ripr check` human output names a Python or TypeScript preview analysis
  limit in plain words, for example `Analysis limit (imports not followed)`,
  instead of its wire token such as `missing_import_graph`. The Safe next
  action, the Analyzer limit line, evidence details and the no-repair-start
  reason all use the same words. JSON `static_limit_kind`, `missing` and
  `evidence` keep the tokens unchanged (#17471).
