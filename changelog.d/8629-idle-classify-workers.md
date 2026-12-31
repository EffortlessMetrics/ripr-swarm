<!-- section: Changed -->
- `ripr check` on a Rust change keeps all cores busy to the end: changed lines are handed out one by one, so several slow lines of one file no longer run on one core while the others wait (#8629).
