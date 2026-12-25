<!-- section: Fixed -->
- Outside a Git repository, `ripr agent status` now gives the same next step as
  `ripr pilot` for Python and TypeScript code: `git init`, or `ripr check
  --diff PATH`. It used to send the user back to pilot. (#21095)
- `ripr pilot` names a generated file listed in `production_like_targets` as the
  reason nothing was analyzed. It used to say there was no source. (#21095)
