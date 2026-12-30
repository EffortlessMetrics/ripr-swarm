<!-- section: Changed -->
- The Rust helper-chain reading asks whether a crate rebinds a standard
  macro name through the stored per-file macro scans, so a repeat
  `ripr check` or an editor save no longer parses every unchanged file of
  the crate again for the plain scan (a file that does bind a name is
  still read for the wider-context check). On the ripr workspace this scan
  took 22 s of a 55 s save after the failing-edge detail of #18010 began
  asking it once more on one thread (#23104).
