<!-- section: Fixed -->
- `ripr doctor` in a binary built without `lang-python`, run on a Python project with no `ripr.toml`, now says the binary lacks that Cargo feature instead of calling an absent `ripr.toml` invalid and asking you to correct it (#20845).
