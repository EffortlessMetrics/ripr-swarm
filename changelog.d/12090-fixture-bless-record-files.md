<!-- section: Internal / CI -->
- `cargo xtask goldens bless` now writes one record file per bless under the
  fixture's `expected/changelog.d/` instead of appending to the shared
  `expected/CHANGELOG.md`, so two pull requests that bless the same fixture no
  longer conflict in that file. `goldens check` and the PR critic accept either
  record, and a drifted golden with neither still fails (#12090).
