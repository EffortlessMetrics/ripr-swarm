<!-- section: Fixed -->
- Two integration contracts the import left unsatisfiable now hold: the agent
  receipt normalizer keeps an analysis-outcome path outside the workspace root
  visible instead of scrubbing it, and the enum-branch closure fixture imports
  its unrelated module through the crate root so the edition-2024 fixture
  compiles (#16016).
