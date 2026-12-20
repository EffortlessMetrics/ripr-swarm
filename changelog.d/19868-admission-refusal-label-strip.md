<!-- section: Internal / CI -->
- A `merge-ready` request that `Admit PR Candidate` refuses now loses the
  `merge-ready` label automatically, with the first refusal line posted as a
  deduplicated PR comment, so a refused PR cannot keep re-requesting
  qualification and burning admission slots on the same refusal (#19868).
