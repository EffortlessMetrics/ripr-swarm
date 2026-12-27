<!-- section: Fixed -->
- When `ripr gate check` cannot analyze the pull request, `gate-decision.md` and
  `gate-decision.json` now carry the failure and its next step, such as a base
  that does not resolve. Before, they only said that `comments.json` was not
  found (#20358).
