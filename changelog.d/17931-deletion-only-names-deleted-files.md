<!-- section: Fixed -->
- A deletion-only diff no longer reads as "no tracked files changed": the nothing-in-scope human text and the JSON `scope_disclosures` now say deleted files are not analyzed and name them (count and first path), instead of only stderr naming the deletion (#17931).
