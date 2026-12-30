<!-- section: Fixed -->
- Before suggesting a commit for a Rust repair, `ripr check` starts one fewer
  Git process. It still verifies the repository root and the staged and
  working copies (#21209).
