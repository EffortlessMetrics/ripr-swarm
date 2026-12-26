<!-- section: Fixed -->
- `ripr check` is faster on a Rust file with many changed functions. Finding
  the old version of each changed function counted the lines of every function
  in the old file from its start, and rebuilt the old file by moving all later
  lines once per changed line. Both are now single passes. No finding changes
  (#17226).
