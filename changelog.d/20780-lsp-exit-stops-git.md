<!-- section: Fixed -->
- Closing the editor while an analysis runs no longer leaves its `git` process behind: `ripr lsp` stops the cancelled analysis before it exits, also when the program that started it dies (#20780).
