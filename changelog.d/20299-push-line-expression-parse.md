<!-- section: Fixed -->
- Rust: a changed `push` line that also holds a second statement (`out.push(3); out.len();`) no longer stops that finding on an internal error, and a `push` line nested past the parse budget no longer ends `ripr check` with a stack overflow. Both lines are now read as "not one expression" and classified by the ordinary rules (#20299).
