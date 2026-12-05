<!-- section: Changed -->
- TypeScript literal masking memoizes its parser plan per (text, source type),
  so a large diff no longer re-parses each test body on a fresh worker thread
  for every owner and import (zod `--base HEAD~40`: 19 s to 1.7 s wall) (#10925).
