<!-- section: Fixed -->
- `ripr check`: when `ripr.toml` already has a `[languages]` table, the enable hint now names the line to set (`To enable, set this line under [languages] in ripr.toml:`) and prints that line alone. It used to print a second `[languages]` table to add, which is invalid TOML when pasted as written (#15989).
