<!-- section: Fixed -->
- `ripr check` no longer slows down with every uncommitted file. Before it
  prints a repair start with a commit step, it asks Git whether each of those
  files commits safely. It started about 19 Git processes per file; it now asks
  about all of them at once. A check with 150 such files took 33 seconds.
  `ripr pilot` runs the same check (#22092). The check also
  no longer calls every file unverified when `status.showStash` is on and a
  stash exists.
