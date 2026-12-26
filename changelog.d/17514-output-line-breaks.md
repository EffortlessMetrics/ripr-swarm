<!-- section: Security -->
- A line break in a file name or test title no longer starts a new line in
  `ripr check`, `explain`, `repair`, `continue`, `status` or `pilot` reports, in
  the `check` notices on standard error, or in printed commands. A test title
  changes no row but its own. Finding and gap ids percent-encode such a
  character from the path (`%0A`), so ids for these files change; ids for
  ordinary names do not (#17514). The extra pass over `repair`, `continue`,
  `status`, agent card and refusal prose is bounded: it respells a work-tree name only
  where the text quotes it between delimiters, with text before its first break
  and a file extension at its end, and only when Git lists the work tree within
  20 seconds and 16 MiB. Not covered: a line break in the `--root` directory
  name itself; U+2028, U+2029 or NEL in paths quoted by repair refusals and
  other prose outside the terminal-escaped reports; a work tree past those
  bounds. A file name that meets the conditions can still join two rows of that
  prose where its exact spelling coincides with ripr's own text; it cannot add
  text.
