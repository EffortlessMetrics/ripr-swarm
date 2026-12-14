<!-- section: Changed -->
- Rust library embedders: `CheckInput` has five new public fields
  (`perl_facts_path`, `suppression_policy`, `git_timeout`, `git_candidate`,
  `scope`), so a literal that names every field no longer compiles; build it
  with `..CheckInput::default()`. `CheckOutput` gained public and private
  fields and can no longer be built with a struct literal outside `ripr`.
  `Finding`, `Probe` and `StageEvidence` gained fields too. Reading fields and
  calling the 0.10 entry points is unchanged, and `docs/SEMVER.md` now says
  that field growth on these structs is an extension (#17838).
