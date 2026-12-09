<!-- section: Fixed -->
- TypeScript: when one field of a returned object literal written one field per line changes, a test that only reads a different, untouched field no longer reads `exposed`; it reads `weakly_exposed`, the same as for the one-line spelling. A test that reads the changed field keeps `exposed` (#17981).
