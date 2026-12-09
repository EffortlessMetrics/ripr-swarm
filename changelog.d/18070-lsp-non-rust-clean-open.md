<!-- section: Fixed -->
- The language server no longer marks an unchanged Python or TypeScript file
  as "diagnostics paused ... save the file if it is new" when you open it after
  the first analysis, for example by following a lens to a related test. A
  file opened while a refresh is still running keeps the marker until that
  refresh lands (#18070).
