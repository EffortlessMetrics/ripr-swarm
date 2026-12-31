<!-- section: Fixed -->
- `ripr check --committed` reads an `include!`d file that is not `.rs`
  (`tests/table.in`) at `HEAD` when it has uncommitted edits. An uncommitted
  edit there could make a change read `exposed` when the committed test does
  not check it, or take that credit away. A fragment `HEAD` does not hold is
  refused instead of read from disk (#21828).
