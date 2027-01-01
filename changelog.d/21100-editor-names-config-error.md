<!-- section: Fixed -->
- When `ripr.toml` cannot be loaded, the notice in the editor now names the error, such as `TOML parse error at line 2, column 1; ... did you mean mode?`. It used to say only that the configuration needs fixing. After a failed part of an analysis, the VS Code status names the command `ripr: Refresh Full Analysis` and not its internal id (#21100).
