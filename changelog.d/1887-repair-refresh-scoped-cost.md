<!-- section: Changed -->
- `ripr_refresh` over MCP on a repository of 10,000 to 20,000 seams no longer
  reclassifies the whole repository after each edit (tokio: 168-197 s down to
  about 6 s). When every Rust file parses, its completeness verdict now comes
  from the scoped walk's seam count and evidence limitations, as it already did
  under 10,000 seams, so an evidence failure outside the scoped files no longer
  marks the refresh incomplete; `ripr repair` still refuses on one. A
  repository with a declined Rust file keeps the cut and the repo-wide rerun.
  A cold `ripr repair` also skips deriving the compact seam family that only
  `repo-exposure-summary-json` reads, about 40% less CPU on tokio; that output
  derives it on its own first miss (#1887).
