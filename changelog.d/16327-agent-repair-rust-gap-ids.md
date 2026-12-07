<!-- section: Fixed -->
- `ripr agent repair --gap-id` accepts the canonical Rust gap id that
  `ripr check` prints as `Gap ID (for scripts)` and routes it through the
  existing seam repair loop, while TypeScript and Python gap ids keep their
  base-bound repair flow (#16327).
