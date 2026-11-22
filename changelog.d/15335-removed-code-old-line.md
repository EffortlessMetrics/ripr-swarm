<!-- section: Changed -->
- A finding on removed code now reports the old-file line of the code it is
  about. Check JSON adds an optional `base_line` on `base_deleted` and
  `moved_or_renamed` findings, and the removal-only rows of `ripr check`
  print it as `(old line N)`, so two statements removed together no longer
  share one line number. `probe.line` is unchanged and stays the current-file
  position; `base_line` is left out when ripr cannot tell which removed line a
  finding belongs to (#15335).
