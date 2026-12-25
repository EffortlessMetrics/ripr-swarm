<!-- section: Fixed -->
- In `canonical-delta.json`, a moved or renamed item is now keyed by its head
  `canonical_gap_id`, with the base id in `base_canonical_gap_id`. It was keyed
  by the base id, so output that looks a delta up by the head gap never found
  it (#19196).
