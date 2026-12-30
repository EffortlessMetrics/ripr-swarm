<!-- section: Fixed -->
- The test that guards how many Git processes a commit step starts no longer
  fails when `ripr` creates its cache under `target/` before it lists the
  ignored files (#22354).