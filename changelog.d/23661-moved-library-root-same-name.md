<!-- section: Fixed -->
- Rust: when a diff points `[lib] path` at another file and the file named before
  holds a function of the same name, a test that ran that function no longer
  counts as noticing the edit of the new one (#23661).
