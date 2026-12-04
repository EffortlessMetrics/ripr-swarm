<!-- section: Internal / CI -->
- `cargo xtask check-release-targets` now anchors its npm workflow scan to the
  repository and fails closed for escaped-quote, PowerShell-continuation,
  redirection, alternate npm spelling, abbreviated publish/tag, and non-true
  dry-run forms that could otherwise hide an unsafe publish or dist-tag (#9601).
