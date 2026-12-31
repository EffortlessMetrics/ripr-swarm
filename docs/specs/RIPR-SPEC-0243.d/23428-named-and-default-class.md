# RIPR-SPEC-0243 addendum: a class exported by name and as default

**Rule 5, for the methods of a class (#23428).** A module can export one class
twice: `export class Cart {}` with `export default Cart;`, `export { Cart as
default }`, or `export { Cart, Cart as default }`. A test reaches its methods
through the named import and through the default import, under any local name,
also where a barrel says `export { default as Shop } from "./cart"`.

ripr reads the default import as the import of the class's own name. It does so
only while that name is one class declaration of the file and the file never
writes it. A default export that is another value, a rebound class and a mocked
module relate nothing.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/owners/named_default_class.rs`,
  `class_exported_as_default_too`, finds the class.
- `crates/ripr/src/analysis/language/typescript/related_tests.rs` rewrites the
  test's import in `with_class_barrel_imports`.
