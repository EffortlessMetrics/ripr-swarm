<!-- section: Fixed -->
- `ripr check` no longer reports a private name that a commit only renames.
  This covers a leading-underscore Python function or constant, an unexported
  TypeScript or JavaScript one, and a Rust function that shares its name with a
  method such as `.skip_while(..)`. The declaration and every use must change
  together and nothing else on those lines may change (#20251).
