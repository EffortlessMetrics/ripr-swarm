<!-- section: Fixed -->

- Preview-language `no_static_path` findings no longer ask for a first test when the workspace walk skipped entries (symlinks, unreadable paths, excluded test trees, or pruned directories that may hold test files), when Python pytest configuration names non-default collection, or when production sources contain doctest prompts (#21966).