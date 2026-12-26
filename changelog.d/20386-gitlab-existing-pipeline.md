<!-- section: Fixed -->
- `ripr init --ci gitlab` no longer offers only `--force` when the repository has
  its own `.gitlab-ci.yml`. It says how to add the ripr job from a separate file
  with `include:`, and that `--force` replaces the whole pipeline. The generated
  job now sets `GIT_DEPTH` for itself instead of for every job (#20386).
