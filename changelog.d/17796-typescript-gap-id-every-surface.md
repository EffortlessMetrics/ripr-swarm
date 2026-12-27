<!-- section: Fixed -->
- A TypeScript or JavaScript preview finding's gap id
  (`gap:typescript:typescript_preview:<id>`), which `ripr check --json` already
  carried, is now also printed by human output (`Gap ID (for scripts)`), GitHub
  annotations (`Canonical gap:`) and SARIF (`properties.canonical_gap_id`), so
  `ripr agent repair --gap-id` can be fed from any of them (#17796).
