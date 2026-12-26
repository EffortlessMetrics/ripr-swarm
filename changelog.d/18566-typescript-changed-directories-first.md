<!-- section: Changed -->
- TypeScript and JavaScript: in a workspace with more files than ripr reads,
  `ripr check` reads the directories of the changed files and their neighbors
  first. A test close to the change is now usually found before the
  `RIPR_TS_MAX_WORKSPACE_FILES` limit stops the walk (#18566).
