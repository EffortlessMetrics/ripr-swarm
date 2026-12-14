<!-- section: Fixed -->
- A test that calls `Type::name(..)` on a type its own file declares, or imports from an inline module of that file, is no longer credited as pinning the same-named associated function of the changed crate type (#19619).
