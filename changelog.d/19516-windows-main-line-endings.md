<!-- section: Fixed -->
- Eval-sweep refresh: subject checkouts and synthetic-replay clones now record
  `core.autocrlf=false` and `core.eol=lf`, so a host whose git defaults convert
  line endings (Git for Windows) no longer turns subjects into
  "replay source does not match the declared post-image" rows through those
  defaults. Attributes a subject declares itself still apply, and the
  exact-image comparison is unchanged. An output directory materialized on
  such a host before this change keeps its converted files; delete it once.
  An LSP test that wrote a bare Windows path into a command now quotes it the
  way the product does (#19516).
