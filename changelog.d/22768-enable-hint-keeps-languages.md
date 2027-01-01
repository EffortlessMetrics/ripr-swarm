<!-- section: Fixed -->
- When a changed file is in a language ripr did not read, the `enabled = [...]`
  line that `ripr check` and `ripr repair` print now keeps every language that
  is already on. In a TypeScript project it used to read `["python"]`, and
  pasting it turned TypeScript analysis off (#22768).
