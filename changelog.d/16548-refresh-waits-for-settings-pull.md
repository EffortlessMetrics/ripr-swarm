<!-- section: Fixed -->
- Running `ripr.refresh` right after changing a `ripr` editor setting no
  longer loses its seam diagnostics. The language server now waits, for at
  most five seconds, for the settings change to apply before it starts the
  full refresh, instead of starting under the previous settings and having the
  change replace that run with a deferred-seam one (#16548).
