<!-- section: Fixed -->

- Python nested projects now resolve pytest `testpaths` (and related ini path rules) from the nearest configuration above each test file instead of inheriting the repository root's `testpaths`, and collection guidance names the nested config directory when verification should run there. (#21908)