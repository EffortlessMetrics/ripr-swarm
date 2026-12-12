<!-- section: Fixed -->
- `ripr diff` human output no longer prints a `receipt path:` for a receipt
  file it never writes. It now says `receipt: not written`, and the full repo
  context line says that only the changed files were analyzed and names the
  command for whole-repository context. JSON output is unchanged (#17619).
