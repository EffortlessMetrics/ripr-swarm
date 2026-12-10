<!-- section: Internal / CI -->
- `cargo xtask` now reports the workspace version and routes catalog-known
  command informational requests (`--help`, `-h`, `--version`, `-V`) to help
  before command bodies execute, while preserving richer command-owned help and
  command-owned `--version <version>` inputs. The release transaction commands
  render help only for a lone help flag and still refuse malformed mixed input
  (#16549, #16566; the publish-command guard landed in #16579).
