<!-- section: Internal / CI -->
- `cargo xtask` now reports the workspace version and routes catalog-known
  command informational requests (`--help`, `-h`, `--version`, `-V`) to help
  before command bodies execute, while preserving richer command-owned help and
  command-owned `--version <version>` inputs. The release transaction commands
  render help only for a lone help flag and still refuse malformed mixed input,
  no-argument commands (now including `commands`) refuse any trailing input,
  `fixtures new --help` renders help instead of scaffolding, `eval-sweep` and
  its three subcommands are in the command catalog, and `help <topic> --help`
  keeps the topic
  (#16549, #16566; the publish-command guard landed in #16579).
