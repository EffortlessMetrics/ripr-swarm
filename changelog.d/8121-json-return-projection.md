<!-- section: Fixed -->
- A Rust JSON snapshot of a projected return value, such as a count modulo two, keeps the full return open for a more discriminating test (#8121). A snapshot of the whole result keeps its credit after `?`, `.unwrap()`, `.clone()` or `.await`, and inside a `vec![..]`, array or tuple whose other elements are literals or whole results.
