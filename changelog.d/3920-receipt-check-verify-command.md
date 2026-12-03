<!-- section: Fixed -->
- `ripr receipt check` rejects a non-string or blank `verify_command` before
  checking the gap ledger. With `--json`, it reports `input_unusable` and exits
  2, as it already does for a missing command (#3920).
