<!-- section: Changed -->
- `ripr lsp` keeps, on its analysis thread, the per-run syntax products
  that depend only on the text they were read from (helper oracles, closure
  and callback readings, cfg gates, module scopes and the like) between
  saves instead of dropping them after every refresh, so index building
  and the credit passes of a save no longer recompute them for unchanged
  text. Entries no recent refresh used are dropped. Products that read
  cargo metadata or an index are still dropped after every refresh, and
  one-shot commands are unchanged (#13754).
