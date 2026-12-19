<!-- section: Changed -->
- `ripr_refresh` now reports `since_previous` when it replaces an earlier
  snapshot in the same session: items added or removed, class changes,
  related-test count changes, how many items are unchanged and which of those
  still carry a static limitation. A re-check after a test edit used to differ
  from the last one only by its snapshot id, so agents could not tell an
  unchanged verdict from an edit ripr never read (#18063).
