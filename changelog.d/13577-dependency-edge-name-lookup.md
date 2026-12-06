<!-- section: Changed -->
- The cross-package wrapper admit for Rust reach limits looks up same-named
  functions in a by-name map built once per run instead of scanning every
  indexed function for each (finding, test file, entry) question. On ripr's
  own #17021 self-check replay, `ripr check` went from 366 s to 160 s wall
  with byte-identical JSON (#13577).
