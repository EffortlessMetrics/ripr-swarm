<!-- section: Fixed -->
- `ripr check` now follows a changed `if` that sets the local a function returns, such as `let mut out = "low"; if n > 5 { out = "high"; } out`, so a boundary test clears it. (#21472)
