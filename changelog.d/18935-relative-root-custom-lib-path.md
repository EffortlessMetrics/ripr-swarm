<!-- section: Fixed -->
- Analysis no longer changes a finding's class with the spelling of a relative `--root`: with two or more leading `..` (`--root ../..`), a package whose `[lib] path` is not `src/lib.rs` lost its custom library root, so a `weakly_exposed` boundary finding read as `infection_unknown` ("call identity does not resolve to the owner") (#18935).
