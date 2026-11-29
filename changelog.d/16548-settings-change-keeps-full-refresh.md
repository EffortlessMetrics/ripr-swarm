<!-- section: Fixed -->
- Changing a `ripr` editor setting right after `ripr.refresh` no longer
  replaces the full refresh with a deferred-seam run. The language server now
  re-runs at the scope the settings change invalidated, so seam diagnostics
  arrive without a second refresh (#16548).
