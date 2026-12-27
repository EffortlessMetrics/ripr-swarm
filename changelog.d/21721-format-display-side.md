<!-- section: Fixed -->
- Rust: `assert_eq!(format!("{}", W(1)), "w=1")` now counts as an exact check of a changed `Display::fmt`, as `W(1).to_string()` does, also when the text sits in a plain `let` first (#21721).
