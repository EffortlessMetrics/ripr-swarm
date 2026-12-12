<!-- section: Fixed -->
- TypeScript preview now recognizes when a test passes a plain string of exactly the length checked by a changed comparison. It counts UTF-16 code units, so `"🦀"` has length two (#11137).
