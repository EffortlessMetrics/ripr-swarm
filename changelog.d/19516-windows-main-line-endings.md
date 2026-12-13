<!-- section: Fixed -->
- Eval-sweep refresh: subject checkouts and synthetic-replay clones now record
  `core.autocrlf=false` and `core.eol=lf`, so a host whose git defaults convert
  line endings (Git for Windows) no longer turns every subject into a
  "replay source does not match the declared post-image" row. The exact-image
  comparison is unchanged. An LSP test that wrote a bare Windows path into a
  command now quotes it the way the product does (#19516).
