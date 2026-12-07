<!-- section: Fixed -->
- `ripr review-comments` JSON accepts the preview skip recoveries
  (`declare_handwritten_files`, `declare_preview_excluded_patterns`,
  `rename_generated_marked_source`). A diff touching a skipped TypeScript tool
  config such as `jest.config.js` previously failed schema validation (#17093).
