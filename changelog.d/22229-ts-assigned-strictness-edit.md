<!-- section: Fixed -->
- TypeScript preview: an edit that only makes an equality strict or loose in an
  assigned or returned value (`r = value == null ? 1 : 2` to
  `r = value === null ? 1 : 2`) was called tested by a test at `null`, where both
  versions agree. It now needs the input that tells them apart (`undefined`), as in
  a condition, and the finding names that input (#22229).
