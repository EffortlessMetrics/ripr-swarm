<!-- section: Fixed -->
- Python preview: when a comparison's constant moves (`score >= 70` to `score >= 71`), a test is credited only if its input falls where the old and the new comparison disagree (`score == 70`). A test at the new constant, which passes on both versions, no longer reads `exposed`, and the missing input named is the one that separates them (#18250).
