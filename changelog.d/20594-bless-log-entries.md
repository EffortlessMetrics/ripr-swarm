<!-- section: Internal / CI -->
- `cargo xtask goldens bless` now records each bless in its own file under the fixture's `expected/bless-log/` instead of appending to `expected/CHANGELOG.md`, so two pull requests that re-bless the same fixture no longer conflict on the log. Existing `expected/CHANGELOG.md` files stay as the earlier history (#20594).
