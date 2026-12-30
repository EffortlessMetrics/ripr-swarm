<!-- section: Fixed -->
- `ripr check` no longer slows down sharply on a Rust file with many replaced
  lines. Probe seeding rebuilt the file's old-line/new-line pairing map for
  every added line, and again for every added line of every removed bare
  literal, so a file with 1,000 one-line value edits took 87 s. It now builds
  the map once per file: the same diff takes 9.6 s, and 500 edits take 1.9 s
  instead of 9.6 s. No finding changes (#17226).
