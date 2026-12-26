<!-- section: Security -->
- A line break in a file name or test title no
  longer starts a new line in `ripr check`, `explain`, `repair`, `continue`,
  `status` or `pilot` reports, or in printed commands. Finding and gap ids
  percent-encode such a character from the path (`%0A`), so ids for these files
  change; ids for ordinary names do not (#17514). Not covered: a line break in
  the `--root` directory name itself, and U+2028, U+2029 or NEL in paths quoted
  by repair refusals and other prose outside the terminal-escaped reports. A file
  whose name holds a line break and ends in a file extension can still join two
  report rows where its exact spelling coincides with ripr's own text; it cannot
  add text.
