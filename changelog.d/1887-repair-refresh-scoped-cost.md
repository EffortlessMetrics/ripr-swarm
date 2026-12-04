<!-- section: Changed -->
- `ripr_refresh` over MCP on a repository of 10,000 to 20,000 seams no longer
  reclassifies the whole repository after each edit (tokio: 168-197 s down to
  about 6 s); the completeness verdict is decided from the scoped walk's seam
  count and evidence limitations, as it already was under 10,000 seams. A cold
  `ripr repair` also skips deriving the badge and summary compact seam family,
  about 40% less CPU on tokio; `ripr badge` derives it on its own first miss
  (#1887).
