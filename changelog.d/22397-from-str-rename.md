<!-- section: Fixed -->
- Rust now follows re-exports through file renames when checking a changed `FromStr` arm. A passing parse of a different type before the rename no longer clears the arm (#22397).
