<!-- section: Fixed -->
- `ripr gate evaluate --gap-ledger` no longer sends a Rust user to a ledger that
  always passes. A file that is not a ledger now gets a route that works, also
  when it carries another schema version, and a `--check-output` ledger that
  recorded none of its report's findings is a `config_error` instead of a `pass`
  (#20554).
