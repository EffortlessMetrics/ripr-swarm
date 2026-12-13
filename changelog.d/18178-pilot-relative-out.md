<!-- section: Docs -->
- `ripr help pilot` and the CLI and configuration references say that a relative
  `--out` resolves against the current directory, not `--root`, unlike the
  default packet directory, which sits under the resolved root (#18178).
