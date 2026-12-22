<!-- section: Added -->

- Tests: the first-hour next-action conformance harness gains an attempt-identity control (an unknown attempt id stays `corrupt_or_unavailable` and borrows no state from the live attempt) and a terminal-idempotency row (repeating `ripr continue` on a finished attempt confirms it without duplicating the attempt or its receipt) (#6307).
