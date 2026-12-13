<!-- section: Fixed -->
- The Model Context Protocol adapter's repair-card custody check no longer hangs when the checkout has a FIFO at a captured source file. The captured source is re-read only when it is a regular file now, so a planted FIFO reads as an unreadable captured path — the typed `stale_snapshot` refusal the adapter already gives — instead of blocking the server on `open` (#19222).
