<!-- section: Fixed -->
- A Python class whose only base is `object` or an empty class of the same module no longer reads `exposed` for a changed constructor guard when no test builds it with the boundary input. The constructor calls are now read as they are for a class with no base, so the finding is `weakly_exposed` and names the unmatched input (#19864).
