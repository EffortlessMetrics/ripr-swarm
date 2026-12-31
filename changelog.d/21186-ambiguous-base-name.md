<!-- section: Fixed -->
- `ripr gate check` and `ripr review-comments` say so when the `--base` or
  `--head` name is both a tag and a branch at different commits. Git reads the
  tag, which could make the diff empty and the gate read `pass` (#21186).
