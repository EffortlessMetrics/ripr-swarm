<!-- section: Fixed -->
- `ripr gate evaluate` warns when the PR guidance was written for a commit
  other than the one checked out, and no longer reports a plain `pass` for it.
  Guidance with an unsupported `schema_version` is a `config_error` instead of
  being read as the supported version (#20359).
