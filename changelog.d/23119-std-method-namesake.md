<!-- section: Fixed -->
- Rust: a changed method with the name of a standard one (`cloned`, `len`) no longer reads `exposed` because another function calls the standard method, as in `items.iter().cloned()` or `text.len()` for a `text: &str`. A test of that other function counted as a test that may run the change, and its unrelated assertion was credited (#23119).
