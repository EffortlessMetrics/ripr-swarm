<!-- section: Fixed -->
- Rust: a changed error built in a `map_err` or `ok_or_else` closure (`.map_err(|e| Error::Io(..))?`) no longer reads `exposed` because a test pins another variant of the same enum (#21938).
