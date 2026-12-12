<!-- section: Fixed -->
- `ripr agent repair --gap-id ... --phase before` for a Python or TypeScript
  gap now prints the missing discriminator (for example `n == 10`) and, for
  TypeScript, the assertion shape, as a Rust start already does, instead of
  naming only the test file to edit (#18832).
