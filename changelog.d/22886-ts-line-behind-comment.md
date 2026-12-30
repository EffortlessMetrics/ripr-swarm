<!-- section: Fixed -->
- TypeScript preview: a changed line that starts with a block comment, as
  `/* heavy */ if (weight > 11) return 5;`, gets its finding (#22886).
- TypeScript preview: an edit that touches only a block comment, as
  `return n; /* a */` to `return n; /* b */`, no longer gives a finding (#22886).
