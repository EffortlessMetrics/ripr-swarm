<!-- section: Fixed -->
- TypeScript preview: a source or test file saved with a UTF-8 byte-order mark
  (as some Windows editors write) reads the same as one without it. Before, the
  mark stayed in the text the analyzer read while the diff parser dropped it, so
  an `exposed` finding such as a named-constant boundary test could read
  `weakly_exposed` or `static_unknown` (#18315).
