<!-- section: Internal / CI -->
- `cargo xtask python-judged-panel replay` now requires an explicit existing
  `--ripr-bin` path and writes candidate records under a separated `--out`
  root, so PATH cannot silently select the analyzer and replay output cannot
  overlap accepted panel state (#3562).
