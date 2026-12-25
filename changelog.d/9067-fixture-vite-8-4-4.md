<!-- section: Fixed -->
- Fixture test inputs move their locked vite from 8.3.5 to 8.4.4, which is past
  the advisory fixed in 8.3.7. All fourteen vitest fixture lockfiles move
  together, and the `blind_journey_installed_typescript` snapshot digests, git
  commit/tree identities and executor corpus bindings are re-derived with them
  (#9067).
