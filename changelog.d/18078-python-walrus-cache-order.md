<!-- section: Fixed -->
- A Python function that binds names with `:=` no longer makes a debug
  build of `ripr check` stop with "a stored envelope served facts a fresh
  extraction ... does not produce" on a warm cache. The walrus targets were
  collected in hash order and stored in that order, so a cached file never
  matched a fresh read of itself; they are now kept in sorted order (#18078).
