<!-- section: Fixed -->
- TypeScript preview: an edit that only makes an equality in a condition strict or
  loose (`if (value == null)` to `if (value === null)`) was called tested by a test at `null`,
  where both versions agree. It now needs the input that tells them apart
  (`undefined`), and the finding names that input. A test that passes it
  directly gets credit instead of a request to repeat it (#20481).
