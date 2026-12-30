<!-- section: Fixed -->
- TypeScript preview: a check of a thrown error keeps its credit when the edit
  removes a null guard inside the error's message, when the thrown class is an
  import named like a built-in error, and when the brace of a promise executor
  stands on the next line (#22004).
