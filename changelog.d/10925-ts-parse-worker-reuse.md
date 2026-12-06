<!-- section: Changed -->
- The TypeScript adapter reuses one large-stack parse worker per calling thread
  (retired after 10 s idle or a panic) instead of spawning a 256 MiB-stack
  thread for every parse (zod `--base HEAD~40`: 23,754 thread spawns to 102) (#10925).
