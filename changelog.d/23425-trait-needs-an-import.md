<!-- section: Fixed -->
- Rust: a file that cannot be read for names (`include!`, `quote! { fn #name }`) in a package the change does not touch no longer costs every method call its credit. A test whose imports are all read cannot reach a trait declared there (#23425)
