<!-- section: Added -->

- Tests: the first-hour next-action conformance harness gains a missing-artifact control: deleting an attempt's `attempt.json` leaves `ripr status` naming it `corrupt_or_unavailable` with no fabricated state, and `ripr continue` refuses without creating a replacement attempt (#6307).
