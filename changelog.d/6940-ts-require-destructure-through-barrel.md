<!-- section: Fixed -->
- TypeScript: a test that destructures a changed function from `require("<barrel>")` inside its body, where the barrel re-exports it, now counts as calling it through the re-export chain instead of being reported as an unrelated binding (#6940).
