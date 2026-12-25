<!-- section: Fixed -->
- `ripr check` on a TypeScript workspace with directory symlinks is faster,
  with the same findings. The search for files that import through a skipped
  link reads each file once for all the links, on the available cores, and
  parses only the files that can spell a link's name. On four cores a warm
  check of Next.js goes from about 32 s to 15.5 s (#20592).
