<!-- section: Fixed -->
- Deleting a Rust function and adding a test in the same change no longer hides
  the deleted statements. Git can place the deleted lines inside the new test,
  and `ripr check` then took them for test code (#22044).
