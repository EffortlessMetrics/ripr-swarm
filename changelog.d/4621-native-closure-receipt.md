<!-- section: Internal / CI -->
- Release server builds now write `native-closure.json` for each platform: the
  shared libraries, glibc or macOS floor and architecture read from the built
  executable. A build that needs more than its platform tag promises stops
  before it is packed (#4621, #4622, #4623).
