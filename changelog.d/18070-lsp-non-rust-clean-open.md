<!-- section: Fixed -->
- The language server no longer marks an unchanged Python or TypeScript file
  as "diagnostics paused ... save the file if it is new" when you open it after
  the first analysis, for example by following a lens to a related test. A
  file opened while a refresh is still running, or created or rewritten on
  disk after the last analysis started, keeps the marker until a refresh
  covers it (#18070).
