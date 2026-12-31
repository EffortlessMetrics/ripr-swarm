<!-- section: Changed -->
- When many Rust assertions exercise the same changed condition, `ripr check`
  reuses its check of the function’s branches. It still checks what each
  assertion observes (#13577).
